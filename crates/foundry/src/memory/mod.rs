//! What a Foundry project remembers about a person.

mod builder;
mod store;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::{Telemetry, features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Result, Role};
use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn, Session, Turn, Values};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub use builder::FoundryMemoryBuilder;
use builder::{MessageFilter, ScopeOf};
use store::{Progress, Store};

/// Gives an agent the memories of a memory store in a Foundry project, and lets the store learn from each run.
///
/// The first run of a session loads what the store knows about the person in general. Each run searches for memories that fit its new
/// messages, and all of them go to the model as one message. After the run the store gets the texts of the person and of the agent. It
/// learns from them later, see [`FoundryMemory::wait_for_updates`].
///
/// When the store fails, the run goes on without memories, and the log has a warning. No log has the scope, a message or a memory.
///
/// ```no_run
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry::{FoundryChatClient, FoundryMemory, FoundryProject};
///
/// # fn example(project: FoundryProject) -> Result<ChatAgent> {
/// let memory = FoundryMemory::builder().project(project.clone()).store("notes").scope("user-1").build()?;
/// let client = FoundryChatClient::builder().project(project).model("gpt-5").build()?;
/// ChatAgent::builder(client).provider(memory).build()
/// # }
/// ```
#[derive(Clone)]
pub struct FoundryMemory(Arc<Inner>);

struct Inner {
    id: String,
    store: Store,
    scope: ScopeOf,
    prompt: String,
    update_delay: u32,
    max_memories: Option<u32>,
    searched: Option<MessageFilter>,
    stored: Option<MessageFilter>,
}

/// What a session keeps. The names are the ones of Python.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// The general memories were asked for.
    initialized: bool,
    static_memories: Vec<Memory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_search_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_update_id: Option<String>,
    /// The last update that nobody has seen at its end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_update_id: Option<String>,
    /// To whom all of this belongs.
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    /// Changes each time when the session forgets all of this. So late work of a run from before does not bring anything back.
    #[serde(skip_serializing_if = "Option::is_none")]
    record: Option<String>,
    #[serde(flatten)]
    others: JsonMap,
}

#[derive(Clone, Serialize, Deserialize)]
struct Memory {
    #[serde(default)]
    content: String,
}

impl State {
    /// Forgets all when it belongs to another person. The answer is the record of this person.
    fn belongs_to(&mut self, scope: &str) -> String {
        if !self.is_of(scope) {
            *self = Self::default();
        }
        self.scope.get_or_insert_with(|| scope.to_owned());
        self.record.get_or_insert_with(new_record).clone()
    }

    /// True when nothing in it is about another person.
    fn is_of(&self, scope: &str) -> bool {
        self.scope.as_deref().is_none_or(|known| known == scope)
    }
}

/// A name that no other record has.
fn new_record() -> String {
    Uuid::new_v4().simple().to_string()
}

impl Inner {
    /// Changes what the session keeps in this record. When the session has another one in the meantime, for example because it belongs to
    /// another person or somebody deleted the memories, nothing changes.
    fn keep(&self, session: &Session, record: &str, change: impl FnOnce(&mut State)) -> Result<()> {
        if !session.contains(&self.id) {
            return Ok(());
        }
        session.update(&self.id, |state: &mut State| {
            if state.record.as_deref() == Some(record) {
                change(state);
            }
        })
    }
}

impl FoundryMemory {
    /// The id of a memory that got none.
    pub const DEFAULT_ID: &'static str = "foundry_memory";

    /// Starts to make a memory.
    pub fn builder() -> FoundryMemoryBuilder {
        FoundryMemoryBuilder::default()
    }

    /// The name of the memory store.
    #[must_use]
    pub fn store_name(&self) -> &str {
        &self.0.store.name
    }

    /// The text before the memories in the message to the model.
    #[must_use]
    pub fn prompt(&self) -> &str {
        &self.0.prompt
    }

    /// How many seconds the service waits for more messages before it learns from them.
    #[must_use]
    pub fn update_delay(&self) -> u32 {
        self.0.update_delay
    }

    /// The scope of a session.
    ///
    /// # Errors
    ///
    /// The scope is empty.
    pub fn scope(&self, session: &Session) -> Result<String> {
        let scope = (self.0.scope)(session);
        if scope.trim().is_empty() {
            let text = "The session has no scope for its memories.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(scope)
    }

    /// Waits until the store has learned from the last run of this session, and asks for it at this interval. Stop it by dropping it.
    ///
    /// The service waits for its [delay](FoundryMemoryBuilder::update_delay) before it starts.
    ///
    /// # Errors
    ///
    /// The store could not learn, or it does not answer. A later call asks again.
    pub async fn wait_for_updates(&self, session: &Session, interval: Duration) -> Result<()> {
        let id = &self.0.id;
        let state = session.get::<State>(id)?;
        let Some(update) = state.and_then(|state| state.pending_update_id) else {
            return Ok(());
        };
        while let Progress::Waits = self.0.store.progress(&update).await? {
            tokio::time::sleep(interval).await;
        }
        if !session.contains(id) {
            return Ok(());
        }
        session.update(id, |state: &mut State| {
            // A run in the meantime can have sent a newer one.
            state
                .pending_update_id
                .take_if(|pending| *pending == update);
        })
    }

    /// Deletes all memories of the scope of this session. A scope without memories is no error.
    ///
    /// The session forgets them too. When it changes to another scope in the meantime, it keeps what it has for that one.
    ///
    /// # Errors
    ///
    /// The session has no scope, or the store refuses the request.
    pub async fn delete_memories(&self, session: &Session) -> Result<()> {
        let scope = self.scope(session)?;
        // The session has general memories in its state. They go first, because nobody knows what the store did when somebody drops this
        // call. After a failure the next run loads them again.
        let id = &self.0.id;
        let clean = |state: &mut State| {
            if state.is_of(&scope) {
                state.initialized = false;
                state.static_memories.clear();
                state.record = Some(new_record());
            }
        };
        // Nobody can use a state that cannot be read, and it must not stop a deletion.
        if session.contains(id) && session.update(id, clean).is_err() {
            session.remove(id);
        }
        self.0.store.delete_scope(&scope).await?;
        // A run in the meantime can have loaded memories that the store still had.
        let is_of_scope = |state: &State| state.is_of(&scope);
        if session.remove_if(id, is_of_scope).is_err() {
            session.remove(id);
        }
        Ok(())
    }

    /// Makes the memory store when the project does not have it. The models are names of deployments. `true` when this call made it.
    ///
    /// # Errors
    ///
    /// The project refuses the request.
    pub async fn ensure_store(
        &self,
        chat_model: &str,
        embedding_model: &str,
        description: Option<&str>,
    ) -> Result<bool> {
        let store = &self.0.store;
        store
            .create_if_missing(chat_model, embedding_model, description)
            .await
    }

    /// The general memories, and the record of the session that they belong to. The first run of a session loads them.
    async fn general(
        &self,
        session: &Session,
        scope: &str,
        values: &Values,
    ) -> Result<(Vec<String>, String)> {
        let Inner { id, store, .. } = &*self.0;
        let (record, state) = session.update(id, |state: &mut State| {
            (state.belongs_to(scope), state.clone())
        })?;
        if state.initialized {
            let known = state.static_memories.into_iter();
            return Ok((known.map(|memory| memory.content).collect(), record));
        }
        let found = store.search(scope, Vec::new(), None, self.0.max_memories);
        let found = found.await.map_or_else(
            |error| {
                self.warn("The general memories are not there.", &error, values);
                Vec::new()
            },
            |found| found.memories,
        );
        self.0.keep(session, &record, |state| {
            // Also after an error, so that a broken store does not slow down each run.
            state.initialized = true;
            let memories = found.iter().cloned();
            state.static_memories = memories.map(|content| Memory { content }).collect();
        })?;
        Ok((found, record))
    }

    /// The memories that fit the new messages.
    async fn fitting(
        &self,
        session: &Session,
        (scope, record): (&str, &str),
        items: Vec<Value>,
    ) -> Result<Vec<String>> {
        let Inner { id, store, .. } = &*self.0;
        let previous = session.read(id, |state: Option<&State>| {
            let state = state.filter(|state| state.record.as_deref() == Some(record));
            state.and_then(|state| state.previous_search_id.clone())
        })?;
        let found = store.search(scope, items, previous, self.0.max_memories);
        let found = found.await?;
        if !found.memories.is_empty() && found.search_id.is_some() {
            self.0.keep(session, record, |state| {
                state.previous_search_id = found.search_id;
            })?;
        }
        Ok(found.memories)
    }

    async fn recall(&self, turn: &mut Turn) -> Result<()> {
        let session = turn.session.clone();
        let scope = self.scope(&session)?;
        let (mut memories, record) = self.general(&session, &scope, &turn.values).await?;
        let filter = self.0.searched.as_ref();
        let texts = turn.input.iter().filter_map(|it| text_of(it, filter));
        let items: Vec<_> = texts.map(|text| item("user", &text)).collect();
        if items.is_empty() {
            return Ok(());
        }
        match self.fitting(&session, (&scope, &record), items).await {
            Ok(found) => memories.extend(found),
            Err(error) => self.warn("The search for memories failed.", &error, &turn.values),
        }
        memories.retain(|memory| !memory.trim().is_empty());
        if !memories.is_empty() {
            let text = format!("{}\n{}", self.0.prompt, memories.join("\n"));
            turn.add_messages(&self.0.id, [Message::user(text)]);
        }
        tracing::debug!(
            store = self.store_name(),
            count = memories.len(),
            "the run has memories"
        );
        Ok(())
    }

    async fn learn(&self, turn: &FinishedTurn) -> Result<()> {
        let filter = self.0.stored.as_ref();
        let messages = turn.input.iter().chain(&turn.answer.messages);
        let items = messages.filter_map(|message| {
            let role = match &message.role {
                role if *role == Role::USER => "user",
                role if *role == Role::ASSISTANT => "assistant",
                _ => return None,
            };
            Some(item(role, &text_of(message, filter)?))
        });
        let items: Vec<_> = items.collect();
        if items.is_empty() {
            return Ok(());
        }
        let Inner { id, store, .. } = &*self.0;
        let scope = self.scope(&turn.session)?;
        let (record, previous) = turn.session.update(id, |state: &mut State| {
            (state.belongs_to(&scope), state.previous_update_id.clone())
        })?;
        let update = store.update(&scope, items, previous, self.0.update_delay);
        if let Some(update) = update.await? {
            self.0.keep(&turn.session, &record, |state| {
                state.pending_update_id = Some(update.clone());
                state.previous_update_id = Some(update);
            })?;
        }
        Ok(())
    }

    fn warn(&self, what: &str, error: &Error, values: &Values) {
        let store = self.store_name();
        // Safe in a log: `what` is a text of this file.
        tracing::warn!(store, error = %Telemetry::of(values).log_text(error), "{what}");
    }
}

/// The text of a message that a filter chooses. `None` when there is nothing to read in it.
fn text_of(message: &Message, filter: Option<&MessageFilter>) -> Option<String> {
    let text = message.text();
    let is_chosen = !text.trim().is_empty() && filter.is_none_or(|filter| filter(message));
    is_chosen.then_some(text)
}

fn item(role: &str, text: &str) -> Value {
    json!({"type": "message", "role": role, "content": text})
}

impl ContextProvider for FoundryMemory {
    fn id(&self) -> &str {
        &self.0.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::FOUNDRY_MEMORY);
            if let Err(error) = self.recall(turn).await {
                self.warn("The run has no memories.", &error, &turn.values);
            }
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if let Err(error) = self.learn(turn).await {
                self.warn(
                    "The store cannot learn from this run.",
                    &error,
                    &turn.values,
                );
            }
            Ok(())
        })
    }
}

/// The scope is about a person, so it is not shown.
impl fmt::Debug for FoundryMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryMemory")
            .field("id", &self.0.id)
            .field("store", &self.0.store.name)
            .field("project", &self.0.store.project)
            .finish_non_exhaustive()
    }
}
