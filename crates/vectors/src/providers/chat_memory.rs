//! Remembers old conversations.

mod scope;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{
    BoxFuture, Clock, ContextProvider, FinishedTurn, Session, SystemClock, Tool, ToolContext,
    ToolError, Turn, Values, share,
};
use agent_framework_transport::iso_time;
use agent_framework_types::{Error, ErrorKind, JsonMap, Message, Result};
use serde::{Deserialize, Serialize};
use tracing::{Level, enabled, error, info, trace};
use uuid::Uuid;

pub use scope::{MemoryScope, MemoryScopes};

use super::log_data::LogData;
use super::messages::{MessageFilter, chosen, text_of};
use super::ready::Ready;
use super::text_search::{question_of, question_schema};
use crate::Vector;
use crate::collection::{Collection, Search, UpsertOptions};
use crate::definition::{Definition, Field, FieldType};
use crate::embedding::EmbeddingClient;
use crate::store::VectorStore;

const PROMPT: &str = "## Memories\nConsider the following memories when answering user questions:";

/// One message in the store. The names are the ones of the .NET version.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MemoryRecord {
    key: Uuid,
    role: String,
    message_id: Option<String>,
    author_name: Option<String>,
    application_id: Option<String>,
    agent_id: Option<String>,
    user_id: Option<String>,
    session_id: Option<String>,
    content: String,
    created_at: String,
    #[serde(default)]
    content_embedding: Option<Vector>,
}

fn definition(dimensions: usize) -> Result<Definition> {
    let text = |name: &str| Field::data(name, FieldType::Text);
    Definition::new([
        Field::key("Key", FieldType::Uuid),
        text("Role").indexed(),
        text("MessageId").indexed(),
        text("AuthorName"),
        text("ApplicationId").indexed(),
        text("AgentId").indexed(),
        text("UserId").indexed(),
        text("SessionId").indexed(),
        text("Content").full_text_indexed(),
        text("CreatedAt").indexed(),
        Field::vector("ContentEmbedding", dimensions),
    ])
}

type ScopeOf = Arc<dyn Fn(&Session) -> MemoryScopes + Send + Sync>;

/// Remembers the messages of finished runs, and gives the model the ones that fit the question.
///
/// The [scopes](MemoryScopes) say to whom the memories belong. When the store fails, the run goes on without memories, and the log has the
/// error.
///
/// ```
/// use agent_framework_vectors::InMemoryStore;
/// use agent_framework_vectors::providers::{ChatMemory, MemoryScope};
/// # use agent_framework_vectors::embedding::EmbeddingClient;
///
/// # fn run(embedder: impl EmbeddingClient + 'static) -> agent_framework_types::Result<()> {
/// let store = InMemoryStore::new();
/// let scope = |_: &_| MemoryScope::user("user-1").with_application("help-desk").into();
/// let memory = ChatMemory::builder(&store, "memories", 1536, scope).embedder(embedder).build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct ChatMemory(Arc<Inner>);

struct Inner {
    settings: Settings,
    collection: Collection<MemoryRecord>,
    has_embedder: bool,
    ready: Ready,
}

struct Settings {
    id: String,
    scope: ScopeOf,
    /// The name and the description of the tool. `None`: the provider searches before each run.
    tool: Option<(String, String)>,
    prompt: String,
    max_results: usize,
    log_data: LogData,
    search_filter: Option<MessageFilter>,
    input_filter: Option<MessageFilter>,
    answer_filter: Option<MessageFilter>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for ChatMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatMemory")
            .field("id", &self.0.settings.id)
            .field("collection", &self.0.collection.name())
            .finish_non_exhaustive()
    }
}

/// The settings of a [`ChatMemory`].
#[must_use]
pub struct ChatMemoryBuilder<'a> {
    store: &'a dyn VectorStore,
    collection: String,
    dimensions: usize,
    embedder: Option<Arc<dyn EmbeddingClient>>,
    settings: Settings,
}

impl ChatMemory {
    /// A memory in the collection with this name. `scope` runs one time for each session; the session keeps its answer.
    pub fn builder(
        store: &dyn VectorStore,
        collection: impl Into<String>,
        dimensions: usize,
        scope: impl Fn(&Session) -> MemoryScopes + Send + Sync + 'static,
    ) -> ChatMemoryBuilder<'_> {
        ChatMemoryBuilder {
            store,
            collection: collection.into(),
            dimensions,
            embedder: None,
            settings: Settings {
                id: "ChatHistoryMemoryProvider".to_owned(),
                scope: Arc::new(scope),
                tool: None,
                prompt: PROMPT.to_owned(),
                max_results: 3,
                log_data: LogData::Hidden,
                search_filter: None,
                input_filter: None,
                answer_filter: None,
                clock: Arc::new(SystemClock),
            },
        }
    }

    fn scopes(&self, session: &Session) -> Result<MemoryScopes> {
        let settings = &self.0.settings;
        if let Some(scopes) = session.get(&settings.id)? {
            return Ok(scopes);
        }
        let scopes = (settings.scope)(session);
        session.set(&settings.id, scopes.clone());
        Ok(scopes)
    }

    /// The memories for a question, as a text for the model. Empty when there are none.
    async fn find(&self, question: &str, scope: &MemoryScope) -> Result<String> {
        if question.trim().is_empty() {
            return Ok(String::new());
        }
        let Inner {
            settings,
            collection,
            ready,
            ..
        } = &*self.0;
        ready.ensure(collection).await?;
        let search = Search::text(question)
            .filter(scope.filter())
            .top(settings.max_results);
        let found = collection.search(search).await?.collect().await?;
        let user = settings.log_data.show(scope.user_id());
        // Safe in a log: `scope` has ids without the one of the person, and `user` is what the setting `log_data` allows.
        info!(count = found.len(), ?scope, %user, "The chat memory has search results.");
        let texts = found.iter().map(|found| found.record.content.as_str());
        let texts: Vec<_> = texts.filter(|text| !text.trim().is_empty()).collect();
        if texts.is_empty() {
            return Ok(String::new());
        }
        let answer = format!("{}\n{}", settings.prompt, texts.join("\n"));
        if enabled!(Level::TRACE) {
            let (input, output) = (
                settings.log_data.show(question),
                settings.log_data.show(&answer),
            );
            // Safe in a log: `scope` has ids, and the setting `log_data` allows `input`, `output` and `user`.
            trace!(%input, %output, ?scope, %user, "The chat memory gives these memories.");
        }
        Ok(answer)
    }

    async fn remember(&self, turn: &FinishedTurn, scope: &MemoryScope) -> Result<()> {
        let Inner {
            settings,
            collection,
            has_embedder,
            ready,
        } = &*self.0;
        let input = chosen(settings.input_filter.as_ref(), &turn.context, &turn.input);
        let filter = settings.answer_filter.as_ref();
        let is_chosen = |message: &&Message| filter.is_none_or(|filter| filter(message));
        let answers = turn.answer.messages.iter().filter(is_chosen);
        let created_at = iso_time(settings.clock.wall(), 7);
        let record = |message: &Message| {
            // Without a text there is nothing to find, for example in a tool call.
            let content = text_of(message)?;
            Some(MemoryRecord {
                key: Uuid::new_v4(),
                role: message.role.to_string(),
                message_id: message.message_id.clone(),
                author_name: message.author_name.clone(),
                application_id: scope.application.clone(),
                agent_id: scope.agent.clone(),
                user_id: scope.user.clone(),
                session_id: scope.session.clone(),
                content_embedding: Some(Vector::source(content.as_str())),
                content,
                created_at: created_at.clone(),
            })
        };
        let records: Vec<_> = input
            .into_iter()
            .chain(answers)
            .filter_map(record)
            .collect();
        if records.is_empty() {
            return Ok(());
        }
        ready.ensure(collection).await?;
        // Without an own client the store gets the text and makes the vector.
        let options = if *has_embedder {
            UpsertOptions::new()
        } else {
            UpsertOptions::keep_vectors()
        };
        collection.upsert_with(&records, &options).await?;
        Ok(())
    }

    /// The memory never stops a run.
    fn log(&self, error: &Error, values: &Values, scope: Option<&MemoryScope>, what: &str) {
        let user = scope.map(|scope| self.0.settings.log_data.show(scope.user_id()));
        // Safe in a log: `scope` has ids, the setting `log_data` allows `user`, and `what` is a text of this file.
        error!(error = %Telemetry::of(values).log_text(error), ?scope, user = user.as_deref(), "The chat memory could not {what}.");
    }

    fn tool(&self, name: &str, description: &str, scope: MemoryScope) -> Tool {
        let memory = self.clone();
        let run = move |arguments: JsonMap, _: ToolContext| {
            let (memory, scope) = (memory.clone(), scope.clone());
            async move {
                let question = question_of(&arguments)?;
                memory.find(question, &scope).await.map_err(ToolError::from)
            }
        };
        let tool = Tool::with_schema(name, description, question_schema(), run);
        tool.with_property("context_source", self.0.settings.id.as_str())
    }
}

impl ContextProvider for ChatMemory {
    fn id(&self) -> &str {
        &self.0.settings.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let settings = &self.0.settings;
            let scope = match self.scopes(&turn.session) {
                Ok(scopes) => scopes.search,
                Err(error) => {
                    self.log(&error, &turn.values, None, "read its scope");
                    return Ok(());
                }
            };
            if let Some((name, description)) = &settings.tool {
                turn.add_tool(self.tool(name, description, scope));
                return Ok(());
            }
            let filter = settings.search_filter.as_ref();
            let texts = chosen(filter, turn.context(), &turn.input)
                .into_iter()
                .filter_map(text_of);
            let question = texts.collect::<Vec<_>>().join("\n");
            match self.find(&question, &scope).await {
                Ok(text) if text.is_empty() => {}
                Ok(text) => turn.add_messages(&settings.id, [Message::user(text)]),
                Err(error) => self.log(&error, &turn.values, Some(&scope), "search"),
            }
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match self.scopes(&turn.session) {
                Ok(scopes) => {
                    if let Err(error) = self.remember(turn, &scopes.storage).await {
                        self.log(
                            &error,
                            &turn.values,
                            Some(&scopes.storage),
                            "store the messages",
                        );
                    }
                }
                Err(error) => self.log(&error, &turn.values, None, "read its scope"),
            }
            Ok(())
        })
    }
}

impl ChatMemoryBuilder<'_> {
    /// Sets the id of the provider. The session keeps the scopes under it.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.settings.id = id.into();
        self
    }

    /// Sets the client that makes the vectors. Without it the store must make them.
    pub fn embedder(mut self, client: impl EmbeddingClient + 'static) -> Self {
        self.embedder = Some(share(client, |it| it));
        self
    }

    /// Gives the model the tool `Search`, and does not search before a run.
    pub fn on_demand(self) -> Self {
        self.tool(
            "Search",
            "Allows searching for related previous chat history to help answer the user question.",
        )
    }

    /// The same as [`on_demand`](Self::on_demand), with an own name and description.
    pub fn tool(mut self, name: impl Into<String>, description: impl Into<String>) -> Self {
        self.settings.tool = Some((name.into(), description.into()));
        self
    }

    /// Sets the text before the memories.
    pub fn prompt(mut self, text: impl Into<String>) -> Self {
        self.settings.prompt = text.into();
        self
    }

    /// Sets the most memories of one search. Without it: 3.
    pub fn max_results(mut self, count: usize) -> Self {
        self.settings.max_results = count;
        self
    }

    /// Sets if the log can have the id of the person and the texts.
    pub fn log_data(mut self, data: LogData) -> Self {
        self.settings.log_data = data;
        self
    }

    /// Sets which messages make the question. The function sees the messages of the providers before this one too.
    pub fn search_filter(
        mut self,
        filter: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.settings.search_filter = Some(Arc::new(filter));
        self
    }

    /// Sets which messages of the request are stored. The function sees the messages of the other providers too.
    pub fn input_filter(
        mut self,
        filter: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.settings.input_filter = Some(Arc::new(filter));
        self
    }

    /// Sets which messages of the answer are stored.
    pub fn answer_filter(
        mut self,
        filter: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.settings.answer_filter = Some(Arc::new(filter));
        self
    }

    /// Sets the clock, for a test.
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.settings.clock = Arc::new(clock);
        self
    }

    /// Makes the memory. It makes no request.
    ///
    /// # Errors
    ///
    /// The name is empty, a number is 0, or the store cannot keep the records.
    pub fn build(self) -> Result<ChatMemory> {
        let wrong = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        if self.collection.trim().is_empty() {
            return wrong("The name of the collection must not be empty.");
        }
        if self.settings.max_results == 0 {
            return wrong("max_results must be greater than zero.");
        }
        let name = self.collection.as_str();
        let mut collection = Collection::open(self.store, name, definition(self.dimensions)?)?;
        let has_embedder = self.embedder.is_some();
        if let Some(client) = self.embedder {
            collection = collection.with_embedder(client);
        }
        Ok(ChatMemory(Arc::new(Inner {
            settings: self.settings,
            collection,
            has_embedder,
            ready: Ready::default(),
        })))
    }
}
