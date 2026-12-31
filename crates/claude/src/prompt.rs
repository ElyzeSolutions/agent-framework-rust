//! The text that Claude Code gets for the messages of a run.

use agent_framework_core::types::{Message, Role};
use serde_json::json;

const HANDOVER: &str = "The following messages were supplied to this agent in conversation order.\n\
Each JSON record contains the original speaker's role and message content.\n\
Use these messages as context. If the final message is a user request, respond to it while following your instructions.\n";

/// One message of a person is the prompt as it is. Several messages, or one of somebody else, are records of JSON: a text cannot look
/// like the start of another message then.
#[must_use]
pub(crate) fn prompt(messages: &[Message]) -> String {
    match messages {
        [] => String::new(),
        [message] if message.role == Role::USER => message.text(),
        _ => {
            let record = |message: &Message| {
                let (role, text) = (json!(message.role), json!(message.text()));
                // The order of the names is always this one.
                format!("{{\"role\": {role}, \"content\": {text}}}")
            };
            let records: Vec<_> = messages.iter().map(record).collect();
            format!("{HANDOVER}{}", records.join("\n"))
        }
    }
}
