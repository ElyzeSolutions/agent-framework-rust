//! What a client can make up in its messages.

use agent_framework_core::types::{Content, ContentKind, JsonMap};
use serde_json::Value;

use super::host_payload::{MODEL_CONTENT, is_mcp_result, read_model_items};
use super::media::sent_medium;
use super::role::protocol_role;

/// Takes out what a client cannot say, before anything reads or stores its messages. A stored message counts as one of the server.
pub(crate) fn clean_sent(messages: &mut Vec<JsonMap>, trusts_instructions: bool) {
    if !trusts_instructions {
        leave_out_instructions(messages);
    }
    for message in messages {
        clean_sent_items(message);
    }
}

/// Leaves out the messages that would give instructions to the model.
fn leave_out_instructions(messages: &mut Vec<JsonMap>) {
    let before = messages.len();
    messages.retain(|message| protocol_role(message.get("role")) != "system");
    let count = before - messages.len();
    if count > 0 {
        tracing::warn!(
            count,
            "instructions in the messages of a client were left out; the program can trust them with `trust_client_instructions`"
        );
    }
}

/// Leaves only texts and media with an address in the parts for the model, when a client sent this message.
///
/// The client gives back what the server sent, but it can also make a part up: a file of the model service that belongs to another
/// person, or a property that the program trusts. A program with a store has the parts of the server there.
pub(super) fn clean_sent_items(message: &mut JsonMap) {
    if !is_mcp_result(message) {
        return;
    }
    let Some(items) = read_model_items(message.get(MODEL_CONTENT)) else {
        // Without parts the model gets the texts of the answer for the screen.
        message.remove(MODEL_CONTENT);
        return;
    };
    let count = items.len();
    let clean = |item: &Content| match &item.kind {
        ContentKind::Text(text) => Some(Content::text(text.text.as_str())),
        _ => sent_medium(item),
    };
    let kept: Vec<_> = items.iter().filter_map(clean).collect();
    if kept.len() < count {
        tracing::warn!(
            count = count - kept.len(),
            "left out parts of a tool result from a client; only texts and media with an address count there"
        );
    }
    if kept.is_empty() && count > 0 {
        message.remove(MODEL_CONTENT);
        return;
    }
    let kept: Vec<_> = kept.iter().map(|item| item.to_json().into()).collect();
    message.insert(MODEL_CONTENT.to_owned(), Value::Array(kept));
}
