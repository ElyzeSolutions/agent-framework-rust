//! What a program sets for all runs of an agent.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, Session};
use schemars::JsonSchema;

use crate::a2ui::A2ui;
use crate::predict::PredictState;
use crate::snapshots::SnapshotStore;

type StartConversation = Arc<dyn Fn(Session) -> BoxFuture<'static, Result<()>> + Send + Sync>;

/// Who keeps the conversation that the model reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Conversation {
    /// The client sends it, or the snapshot store has it. The server uses nothing that the model service keeps. When the client names
    /// no thread and the service gives an id for the conversation, this id is the id of the thread.
    #[default]
    Client,
    /// The model service. The server keeps the id of the service in the snapshot, and the client never sees it.
    Service,
    /// The model service, and the id of the thread is the id at the service. Use it only when a client may know that id.
    ServiceThread,
}

/// The settings for an agent on a screen.
///
/// ```
/// use agent_framework_ag_ui::{AgUiOptions, PredictState};
///
/// let options = AgUiOptions::new()
///     .state_field("document", serde_json::json!({"type": "string"}))
///     .predict(PredictState::new("document", "write_document", "text"));
/// ```
#[derive(Clone)]
#[must_use]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a switch of its own"
)]
pub struct AgUiOptions {
    pub(crate) state_schema: JsonMap,
    pub(crate) predictions: Vec<PredictState>,
    pub(crate) conversation: Conversation,
    pub(crate) confirms: bool,
    pub(crate) sends_messages: bool,
    pub(crate) snapshots: Option<Arc<dyn SnapshotStore>>,
    pub(crate) uses_thread_id: bool,
    pub(crate) has_structured_answer: bool,
    pub(crate) trusts_instructions: bool,
    pub(crate) protected_keys: Vec<String>,
    pub(crate) start_conversation: Option<StartConversation>,
    pub(crate) a2ui: Option<A2ui>,
}

impl Default for AgUiOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Shows no store.
impl fmt::Debug for AgUiOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgUiOptions")
            .field("state_schema", &self.state_schema)
            .field("predictions", &self.predictions)
            .field("conversation", &self.conversation)
            .field("confirms", &self.confirms)
            .field("sends_messages", &self.sends_messages)
            .field("has_snapshots", &self.snapshots.is_some())
            .finish_non_exhaustive()
    }
}

impl AgUiOptions {
    /// The client keeps the conversation, and a person confirms each change of the state.
    pub fn new() -> Self {
        Self {
            state_schema: JsonMap::new(),
            predictions: Vec::new(),
            conversation: Conversation::Client,
            confirms: true,
            sends_messages: true,
            snapshots: None,
            uses_thread_id: false,
            has_structured_answer: false,
            trusts_instructions: false,
            protected_keys: Vec::new(),
            start_conversation: None,
            a2ui: None,
        }
    }

    /// Adds a field of the state that the agent and the screen share. A field that is missing starts as an empty list when the
    /// schema says `array`, and as an empty object otherwise.
    pub fn state_field(
        mut self,
        name: impl Into<String>,
        schema: impl Into<serde_json::Value>,
    ) -> Self {
        self.state_schema.insert(name.into(), schema.into());
        self
    }

    /// Takes the fields of the state from a JSON Schema: its `properties`, or the object itself when it has none.
    pub fn state_schema(mut self, schema: JsonMap) -> Self {
        self.state_schema = match schema.get("properties") {
            Some(serde_json::Value::Object(fields)) => fields.clone(),
            _ => schema,
        };
        self
    }

    /// The fields of the state, with their schemas.
    #[must_use]
    pub const fn state_fields(&self) -> &JsonMap {
        &self.state_schema
    }

    /// The rules of [`AgUiOptions::predict`].
    #[must_use]
    pub fn predictions(&self) -> &[PredictState] {
        &self.predictions
    }

    /// Takes the fields of the state from a type.
    pub fn state_of<T: JsonSchema>(self) -> Self {
        let schema = schemars::schema_for!(T).to_value();
        self.state_schema(schema.as_object().cloned().unwrap_or_default())
    }

    /// Shows the state while the model still writes the arguments of a tool.
    pub fn predict(mut self, rule: PredictState) -> Self {
        self.predictions.push(rule);
        self
    }

    /// Who keeps the conversation. The default is the client.
    pub const fn conversation(mut self, conversation: Conversation) -> Self {
        self.conversation = conversation;
        self
    }

    /// Must a person confirm a change of the state? The default is yes.
    pub const fn confirm(mut self, is_on: bool) -> Self {
        self.confirms = is_on;
        self
    }

    /// Sends all messages at the end of a run. The default is yes. The stored conversation is complete in both cases.
    pub const fn send_messages(mut self, is_on: bool) -> Self {
        self.sends_messages = is_on;
        self
    }

    /// Keeps the conversations, so a screen can show them again and go on.
    pub fn snapshots(mut self, store: impl SnapshotStore + 'static) -> Self {
        self.snapshots = Some(Arc::new(store));
        self
    }

    /// The same with a store that others use too.
    pub fn shared_snapshots(mut self, store: Arc<dyn SnapshotStore>) -> Self {
        self.snapshots = Some(store);
        self
    }

    /// Are conversations kept?
    #[must_use]
    pub fn has_snapshots(&self) -> bool {
        self.snapshots.is_some()
    }

    /// Uses the id of the thread as the id of the session, as old versions did. Two scopes with the same thread then share the
    /// memory of the agent, so use it only when a thread id cannot be guessed or belongs to one scope.
    pub const fn thread_id_as_session_id(mut self, is_on: bool) -> Self {
        self.uses_thread_id = is_on;
        self
    }

    /// The answer of the agent is a JSON object: its field `message` is the text, and the others are the state. The text of the
    /// model does not go to the screen.
    pub const fn structured_answer(mut self, is_on: bool) -> Self {
        self.has_structured_answer = is_on;
        self
    }

    /// Keeps the messages of a client with the role `system` or `developer`. The default is no: a person who writes to your agent
    /// must not give it instructions, so these messages are left out. Say yes only when your own program makes the requests.
    pub const fn trust_client_instructions(mut self, is_on: bool) -> Self {
        self.trusts_instructions = is_on;
        self
    }

    /// Lets the agent design surfaces for the screen. A request can say no with `injectA2UITool: false` in its `forwardedProps`, and
    /// it can name the tool of the client that the one of the server replaces. An agent that makes surfaces already stays as it is.
    ///
    /// The messages at the end of such a run are not sent again: they would change the order of the surfaces on the screen.
    pub fn a2ui(mut self, settings: A2ui) -> Self {
        self.a2ui = Some(settings);
        self
    }

    /// Keys of the session that belong to the server. A client that sends a state with such a name changes nothing. The keys of
    /// the framework and of the agent are protected without this.
    pub fn protect(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.protected_keys.extend(keys.into_iter().map(Into::into));
        self
    }

    /// Makes a new conversation at the model service before the first run of a thread. The function gets the session, and sets its
    /// [service id](Session::set_service_id). Without it the service makes the conversation with the first answer.
    pub fn start_conversation<F>(mut self, start: F) -> Self
    where
        F: Fn(Session) -> BoxFuture<'static, Result<()>> + Send + Sync + 'static,
    {
        self.start_conversation = Some(Arc::new(start));
        self
    }
}
