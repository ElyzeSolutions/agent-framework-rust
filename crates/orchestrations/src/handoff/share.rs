//! What the other agents see of an answer.

use std::collections::HashSet;

use agent_framework_core::types::{Content, Message};

use super::types::SharedToolCalls;
use crate::conversation::{clean_conversation, named};

/// The part of the messages that the others get. An answer of an agent gets the name of who said it.
///
/// `handoffs` are the names of the tools for a handoff.
pub(super) fn share(
    messages: &[Message],
    speaker: Option<&str>,
    calls: SharedToolCalls,
    handoffs: &HashSet<String>,
) -> Vec<Message> {
    if calls == SharedToolCalls::None {
        let clean = clean_conversation(messages.iter().cloned());
        return named(clean, speaker);
    }
    let mut hidden = HashSet::new();
    let mut shared = Vec::with_capacity(messages.len());
    for message in messages {
        let mut tools = Vec::new();
        for content in &message.contents {
            if is_shown(content, calls, handoffs, &mut hidden) {
                tools.push(content.clone());
            }
        }
        // A call comes behind the text of its message, and a result has a message of its own.
        let mut clean = clean_conversation([message.clone()]);
        if tools.is_empty() {
            shared.append(&mut clean);
            continue;
        }
        let mut message = clean.pop().unwrap_or_else(|| Message {
            author_name: message.author_name.clone(),
            ..Message::new(message.role.clone(), Vec::new())
        });
        message.contents.append(&mut tools);
        shared.push(message);
    }
    named(shared, speaker)
}

/// A service can use the id of a call again after its result. So a hidden id counts only up to the next result.
fn is_shown(
    content: &Content,
    calls: SharedToolCalls,
    handoffs: &HashSet<String>,
    hidden: &mut HashSet<String>,
) -> bool {
    if let Some(call) = content.as_function_call() {
        let is_hidden = calls != SharedToolCalls::All && handoffs.contains(&call.name);
        if is_hidden {
            hidden.insert(call.call_id.clone());
        }
        return !is_hidden;
    }
    let result = content.as_function_result();
    result.is_some_and(|result| !hidden.remove(&result.call_id))
}
