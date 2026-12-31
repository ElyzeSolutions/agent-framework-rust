//! The message that goes to another agent.

use a2a::{Message as WireMessage, Role as WireRole, TaskState};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use uuid::Uuid;

use super::{A2ASession, metadata, parts_from_contents};

/// Writes a message for another agent. For it, each message of this program is one of a user.
///
/// The state links the message to the conversation: when the last task waits for an answer, the message goes to that task. Else it
/// only refers to it.
///
/// # Errors
///
/// The message has no contents, or a content that the protocol does not have.
pub fn message_to_a2a(message: &Message, state: &A2ASession) -> Result<WireMessage> {
    if message.contents.is_empty() {
        let text = "Message.contents is empty; cannot convert to A2AMessage.";
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    let parts = parts_from_contents(&message.contents)?;
    let own_id = message.message_id.clone().filter(|id| !id.is_empty());
    let mut written = WireMessage {
        message_id: own_id.unwrap_or_else(|| Uuid::new_v4().simple().to_string()),
        context_id: state.context_id.clone(),
        task_id: None,
        role: WireRole::User,
        parts,
        metadata: metadata::of_message(&message.additional_properties),
        extensions: None,
        reference_task_ids: None,
    };
    if let Some(task_id) = state.task_id.clone().filter(|id| !id.is_empty()) {
        if state.task_state == Some(TaskState::InputRequired) {
            written.task_id = Some(task_id);
        } else {
            written.reference_task_ids = Some(vec![task_id]);
        }
    }
    Ok(written)
}
