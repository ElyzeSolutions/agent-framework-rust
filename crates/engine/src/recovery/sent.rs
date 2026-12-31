//! What a request to the model has that no history has.

use std::sync::Arc;

use agent_framework_core::keys;
use agent_framework_core::transcript::{Entry, MessageList, Origin};
use agent_framework_core::types::{Letters, Message, spaced_json};

use super::each_call::SavedCall;

/// True for a message of a run that failed. No history has it.
pub(super) fn is_left(entry: &Entry) -> bool {
    matches!(&entry.origin, Origin::History(id) if **id == *keys::SETTLEMENT)
}

/// The messages of the request that a history does not have. A summary is only for the model.
pub(super) fn sent(messages: &MessageList) -> SavedCall {
    let mut call = SavedCall::default();
    for entry in messages.entries() {
        let message = || {
            let mut message = (*entry.message).clone();
            // The history can have messages that this list does not know. One of them can have the same made-up id, and then the history
            // would take this message for a known one.
            let is_made_up = |id: &mut String| messages.is_made_up_id(id);
            message.message_id.take_if(is_made_up);
            message
        };
        match &entry.origin {
            Origin::Context(id) => match call.context.iter_mut().find(|(known, _)| known == id) {
                Some((_, messages)) => messages.push(message()),
                None => call.context.push((Arc::clone(id), vec![message()])),
            },
            Origin::History(_) if !is_left(entry) => {}
            _ if is_summary(entry) => {}
            _ => call.input.push(message()),
        }
    }
    call
}

/// A history can give a message back in another form. Its role and its contents stay.
pub(super) fn mark(message: &Message) -> String {
    let parts = serde_json::json!([message.role, message.contents]);
    spaced_json(&parts, Letters::Unicode, true)
}

fn is_summary(entry: &Entry) -> bool {
    let group = entry.marks.group.as_ref();
    group.is_some_and(|group| {
        !group.summary_of_messages.is_empty() || !group.summary_of_groups.is_empty()
    })
}
