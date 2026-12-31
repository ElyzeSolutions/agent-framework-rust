//! The last answer after a limit. Nobody runs a call of it, so its calls go away, and it always says something.

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, Message, Role,
};

use crate::contents::{is_hosted_approval, is_open_work};

/// The text when the model gives none.
pub(super) const FALLBACK: &str =
    "Function invocation limit reached before a final answer could be produced.";

/// Removes calls from an update. `false`: nothing is left to show.
pub(super) fn keep_update(update: &mut ChatResponseUpdate) -> bool {
    if !update.contents.iter().any(is_open_work) {
        return true;
    }
    update.contents.retain(|content| !is_open_work(content));
    !update.contents.is_empty()
        || update.author_name.is_some()
        || update.response_id.is_some()
        || update.message_id.is_some()
        || update.conversation_id.is_some()
        || update.model.is_some()
        || update.created_at.is_some()
        || update.finish_reason.is_some()
        || update.continuation_token.is_some()
        || update
            .additional_properties
            .as_ref()
            .is_some_and(|properties| !properties.is_empty())
        || update.raw != agent_framework_core::types::Raw::default()
}

/// Removes calls from the answer. When nothing is left that a person can see, the answer gets a fixed text. `true`: it got the text.
pub(super) fn clean_response(response: &mut ChatResponse) -> bool {
    for message in &mut response.messages {
        message.contents.retain(|content| !is_open_work(content));
    }
    let mut contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    if contents.any(|content| is_visible(content) || is_hosted_request(content)) {
        return false;
    }
    let text = vec![Content::text(FALLBACK)];
    match response.messages.last_mut() {
        Some(last) if last.contents.is_empty() => {
            last.role = Role::ASSISTANT;
            last.contents = text;
        }
        _ => response.messages.push(Message::new(Role::ASSISTANT, text)),
    }
    true
}

fn is_hosted_request(content: &Content) -> bool {
    content.as_approval_request().is_some() && is_hosted_approval(content)
}

fn is_visible(content: &Content) -> bool {
    match &content.kind {
        ContentKind::Text(text) => !text.text.trim().is_empty(),
        ContentKind::Error(_) | ContentKind::HostedFile(_) | ContentKind::HostedVectorStore(_) => {
            true
        }
        _ => content.as_media().is_some(),
    }
}
