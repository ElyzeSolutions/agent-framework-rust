//! What the framework writes into the state: the input of a turn, the last message and the conversations.

use agent_framework_core::types::Result;

use super::{WorkflowState, path, store};
use crate::value::{Record, Value};

impl WorkflowState {
    /// Changes an input. An author cannot do this, but a new turn of a conversation does.
    pub(crate) fn set_input(&mut self, name: &str, value: impl Into<Value>) -> Result<()> {
        self.write(&["Workflow", "Inputs", name], value.into())
    }

    /// Remembers the last message in all its forms.
    pub(crate) fn set_last_message(&mut self, text: &str, id: &str) -> Result<()> {
        let message = Record::new().with("Text", text).with("Id", id);
        self.write(&["System", "LastMessage"], message.into())?;
        self.write(&["System", "LastMessageText"], text.into())?;
        self.write(&["System", "LastMessageId"], id.into())
    }

    /// Starts a conversation without messages. A known one starts again.
    pub(crate) fn add_conversation(&mut self, id: &str) -> Result<()> {
        let conversation = Record::new()
            .with("id", id)
            .with("messages", Value::Table(Vec::new()));
        self.write(&["System", "conversations", id], conversation.into())
    }

    /// The messages of a conversation. Without an id it is the one of the workflow.
    pub(crate) fn messages(&self, id: Option<&str>) -> &[Value] {
        let messages = match id {
            Some(id) => path::find(&self.data, &["System", "conversations", id, "messages"]),
            None => path::find(&self.data, &["Conversation", "messages"]),
        };
        messages.and_then(Value::as_table).unwrap_or_default()
    }

    /// Adds a message to one of the conversations. A new id makes a new conversation.
    pub(crate) fn add_message_to(&mut self, id: &str, message: impl Into<Value>) -> Result<()> {
        if path::find(&self.data, &["System", "conversations", id]).is_none() {
            self.add_conversation(id)?;
        }
        self.push(&["System", "conversations", id, "messages"], message.into())
    }

    /// The place of a loop. Nothing: it does not run.
    pub(crate) fn loop_place(&self, id: &str) -> Option<&Record> {
        path::find(&self.data, &[store::LOOPS, id]).and_then(Value::as_record)
    }

    /// Remembers the place of a loop. A blank value forgets it.
    pub(crate) fn set_loop_place(&mut self, id: &str, place: impl Into<Value>) -> Result<()> {
        self.write(&[store::LOOPS, id], place.into())
    }
}
