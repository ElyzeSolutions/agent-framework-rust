//! What a caller learns about a failed turn.

use agent_framework_core::types::{AgentResponse, ContentKind, ErrorContent, Role};
use serde_json::{Value, json};

use super::check::is_control;

/// The errors of an answer that are not the error of a tool. A failed tool does not mean a failed turn.
pub(crate) fn errors(response: &AgentResponse) -> impl Iterator<Item = &ErrorContent> {
    let messages = response
        .messages
        .iter()
        .filter(|message| message.role != Role::TOOL);
    messages
        .flat_map(|message| &message.contents)
        .filter_map(|content| match &content.kind {
            ContentKind::Error(error) => Some(error),
            _ => None,
        })
}

/// The same errors for a change.
pub(crate) fn errors_mut(response: &mut AgentResponse) -> impl Iterator<Item = &mut ErrorContent> {
    let messages = response
        .messages
        .iter_mut()
        .filter(|message| message.role != Role::TOOL);
    messages
        .flat_map(|message| &mut message.contents)
        .filter_map(|content| match &mut content.kind {
            ContentKind::Error(error) => Some(error),
            _ => None,
        })
}

/// A short error without details, which can hold data that must not be saved.
pub(crate) fn terminal_error(response: &AgentResponse) -> Value {
    let error = errors(response).next();
    let part = |text: Option<&String>, space: &str, limit: usize, other: &str| -> String {
        let text = text.map_or("", String::as_str);
        let clean: String = text
            .chars()
            .filter_map(|letter| {
                if is_control(letter) {
                    space.chars().next()
                } else {
                    Some(letter)
                }
            })
            .collect();
        // Cut first and then look for a rest, so that a blank text never gets through.
        let clean: String = clean.trim().chars().take(limit).collect();
        if clean.is_empty() {
            other.to_owned()
        } else {
            clean
        }
    };
    let code = error.and_then(|error| error.error_code.as_ref());
    let message = error.and_then(|error| error.message.as_ref());
    json!({
        "code": part(code, "", 256, "agent_error"),
        "message": part(message, " ", 16_384, "The agent invocation failed."),
    })
}
