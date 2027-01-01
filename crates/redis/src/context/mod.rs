//! Memories: what was said before, for later runs.

mod builder;
mod scope;
mod search;
mod vector;
mod words;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn, Turn};
use agent_framework_types::{Error, ErrorKind, Message, Result, Role};
use redis::{Value, pipe};
use tokio::sync::Mutex;
use uuid::Uuid;

pub use builder::{Distance, RedisContextBuilder};

use crate::RedisConnection;
use crate::error::{Failure, wrong};
use crate::index::{self, Schema, VectorIndex};
use scope::Scope;
use vector::Embedder;

/// The text of a memory. The index has its words.
const TEXT: &str = "content";

/// Gives a run what was said before about its question, and remembers the run.
///
/// Before a run it searches for the words of the question. With an [embedder](RedisContextBuilder::embedder) it also searches for the
/// meaning. After a run it stores the texts of the caller and of the answer.
///
/// It searches in the memories of all sessions of the same application, agent and user. A name that is not set does not limit the search,
/// so set each one that keeps two groups of people apart. The names must come from your program and not from a message.
///
/// The memories and their index are the ones of the Python version: both can work on the same server.
///
/// ```
/// use agent_framework_redis::{RedisConnection, RedisContext};
///
/// # fn run(connection: RedisConnection) -> agent_framework_types::Result<()> {
/// let memory = RedisContext::builder(connection).application_id("shop").user_id("u-17").build()?;
/// # Ok(())
/// # }
/// ```
///
/// Whoever writes to an agent also writes to its memory, and later runs read that. Do not give a run more rights than such a person has.
#[derive(Clone)]
pub struct RedisContext(Arc<Inner>);

struct Inner {
    id: String,
    prompt: String,
    connection: RedisConnection,
    index: String,
    schema: Schema,
    scope: Scope,
    embedder: Option<(Embedder, VectorIndex)>,
    /// The most memories for one run.
    top: usize,
    /// How much the meaning counts, and not the words.
    vector_weight: f64,
    state: Mutex<State>,
}

/// What the provider knows about the index.
#[derive(Default)]
struct State {
    is_ready: bool,
    /// The program wants a new index, one time.
    makes_new: bool,
}

/// One stored message.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RedisMemory {
    /// What was said.
    pub text: String,
    /// Who said it.
    pub role: Role,
    /// The session.
    pub conversation_id: Option<String>,
    /// The id of the message.
    pub message_id: Option<String>,
    /// The name of the author.
    pub author_name: Option<String>,
}

impl RedisContext {
    /// Starts with the default settings. At least one of application, agent and user is necessary.
    pub fn builder(connection: RedisConnection) -> RedisContextBuilder {
        RedisContextBuilder::new(connection)
    }

    /// The name of the index.
    #[must_use]
    pub fn index_name(&self) -> &str {
        &self.0.index
    }

    /// Makes the index when it is not there. Runs that come at the same time wait for the first one.
    async fn ready(&self) -> Result<()> {
        let inner = &*self.0;
        let mut state = inner.state.lock().await;
        if state.is_ready {
            return Ok(());
        }
        let found = index::read(&inner.connection, &inner.index).await?;
        if let Some(found) = &found {
            inner.check(found.schema.as_ref())?;
        }
        if found.is_none() || state.makes_new {
            if found.is_some() {
                // The memories stay, and the new index finds them again.
                index::remove(&inner.connection, &inner.index).await?;
            }
            let create = inner.schema.create(&inner.index);
            let made: Result<Value, Failure> = inner.connection.ask(&create).await;
            let found = index::read(&inner.connection, &inner.index).await?;
            // Somebody else can be faster, and can have other settings.
            match (found, made) {
                (Some(found), _) => inner.check(found.schema.as_ref())?,
                (None, Err(failure)) => return Err(failure.into()),
                (None, Ok(_)) => {
                    let text = "The new Redis index is not there. Somebody deleted it.";
                    return Err(Error::new(ErrorKind::Integration, text));
                }
            }
        }
        *state = State {
            is_ready: true,
            makes_new: false,
        };
        Ok(())
    }

    /// After an error the next run looks at the index again: somebody can have deleted it.
    async fn keep<T>(&self, answer: Result<T, Failure>) -> Result<T> {
        if answer.is_err() {
            self.0.state.lock().await.is_ready = false;
        }
        Ok(answer?)
    }

    async fn remember(&self, turn: &FinishedTurn) -> Result<()> {
        let inner = &*self.0;
        let messages = turn.input.iter().chain(&turn.answer.messages);
        let messages: Vec<_> = messages
            .filter_map(|message| Some((message, text_of(message)?)))
            .collect();
        if messages.is_empty() {
            return Ok(());
        }
        self.ready().await?;
        let vectors = match &inner.embedder {
            Some((embedder, index)) => {
                let texts: Vec<_> = messages.iter().map(|(_, text)| text.as_str()).collect();
                embedder.embed(&texts, index).await?
            }
            None => Vec::new(),
        };
        let mut vectors = vectors.into_iter();
        // The index finds only the keys that start with its prefix.
        let prefix = inner.schema.prefix.as_str();
        let between = if prefix.ends_with(':') { "" } else { ":" };
        // One transaction: the server has all messages of a run or none.
        let mut change = pipe();
        change.atomic();
        for (message, text) in &messages {
            let place = format!("{prefix}{between}{}", Uuid::new_v4());
            change.cmd("HSET").arg(place);
            change.arg("role").arg(message.role.as_str());
            change.arg(TEXT).arg(text);
            let ids = [
                ("message_id", &message.message_id),
                ("author_name", &message.author_name),
            ];
            for (name, value) in ids {
                if let Some(value) = value {
                    change.arg(name).arg(value);
                }
            }
            let mut names = inner.scope.parts();
            names.extend(["thread_id", "conversation_id"].map(|name| (name, turn.session.id())));
            for (name, value) in names {
                change.arg(name).arg(value);
                change
                    .arg(scope::field(name))
                    .arg(scope::token(name, value));
            }
            if let (Some((embedder, _)), Some(vector)) = (&inner.embedder, vectors.next()) {
                change.arg(&embedder.field).arg(vector);
            }
            change.ignore();
        }
        let done = inner.connection.ask(&change).await;
        self.keep(done).await
    }
}

impl Inner {
    fn check(&self, found: Option<&Schema>) -> Result<()> {
        if found == Some(&self.schema) {
            return Ok(());
        }
        wrong(format!(
            "The Redis index '{}' does not fit the settings of this provider. Its memories cannot be changed safely. Delete the existing index and its context hashes, and store the memories again.",
            self.index
        ))
    }
}

/// The text of a message that is worth remembering. Results of tools are not.
fn text_of(message: &Message) -> Option<String> {
    let is_talk = [Role::USER, Role::ASSISTANT, Role::SYSTEM].contains(&message.role);
    let text = message.text();
    (is_talk && !text.trim().is_empty()).then_some(text)
}

impl ContextProvider for RedisContext {
    fn id(&self) -> &str {
        &self.0.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::REDIS);
            let texts = turn.input.iter().map(Message::text);
            let texts: Vec<_> = texts.filter(|text| !text.trim().is_empty()).collect();
            let found = self.find(&texts.join("\n")).await?;
            if !found.is_empty() {
                let text = format!("{}\n{}", self.0.prompt, found.join("\n"));
                turn.add_messages(&self.0.id, [Message::user(text)]);
            }
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::REDIS);
            self.remember(turn).await
        })
    }
}

impl fmt::Debug for RedisContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisContext")
            .field("id", &self.0.id)
            .field("index", &self.0.index)
            .field("connection", &self.0.connection)
            .finish_non_exhaustive()
    }
}
