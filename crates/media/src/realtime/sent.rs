//! What a program sends to a live session.

use agent_framework_core::types::{Content, JsonMap};

use super::{RealtimeItem, RealtimeOptions, RealtimeResponseOptions};

/// One message of the program.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClientMessage {
    /// An id of the program. The service names it when the message causes an error.
    pub id: Option<String>,
    /// What the service must do.
    pub action: ClientAction,
}

/// What the service must do.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum ClientAction {
    /// Change the options of the session.
    UpdateSession(Box<RealtimeOptions>),
    /// Add an item to the conversation. The model does not answer by itself.
    AddItem {
        /// The item.
        item: RealtimeItem,
        /// The id of the item before it. Without one, it comes at the end.
        after: Option<String>,
    },
    /// Let the model answer now.
    Respond(Box<RealtimeResponseOptions>),
    /// Add sound to what the person says.
    AppendAudio(Box<Content>),
    /// The turn of the person ends here. It is only for a session without voice detection.
    CommitAudio,
    /// An event of the service that this version does not know, as it is.
    Raw(JsonMap),
}

impl ClientAction {
    /// A name for logs and traces.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::UpdateSession(_) => "update_session",
            Self::AddItem { .. } => "add_item",
            Self::Respond(_) => "respond",
            Self::AppendAudio(_) => "append_audio",
            Self::CommitAudio => "commit_audio",
            Self::Raw(_) => "raw",
        }
    }
}

impl From<ClientAction> for ClientMessage {
    fn from(action: ClientAction) -> Self {
        Self { id: None, action }
    }
}

impl ClientMessage {
    /// Changes the options of the session.
    #[must_use]
    pub fn update_session(options: RealtimeOptions) -> Self {
        ClientAction::UpdateSession(Box::new(options)).into()
    }

    /// Adds an item to the end of the conversation.
    #[must_use]
    pub fn add_item(item: RealtimeItem) -> Self {
        ClientAction::AddItem { item, after: None }.into()
    }

    /// Lets the model answer now.
    #[must_use]
    pub fn respond(options: RealtimeResponseOptions) -> Self {
        ClientAction::Respond(Box::new(options)).into()
    }

    /// Adds sound to what the person says.
    #[must_use]
    pub fn append_audio(audio: Content) -> Self {
        ClientAction::AppendAudio(Box::new(audio)).into()
    }

    /// Ends the turn of the person.
    #[must_use]
    pub fn commit_audio() -> Self {
        ClientAction::CommitAudio.into()
    }

    /// Sends an event of the service as it is.
    #[must_use]
    pub fn raw(event: JsonMap) -> Self {
        ClientAction::Raw(event).into()
    }

    /// Sets the id of the message.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}
