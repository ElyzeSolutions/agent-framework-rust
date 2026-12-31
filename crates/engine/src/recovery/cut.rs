//! The part of an answer that a service accepts again, although the answer has no end.

use std::collections::HashSet;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseUpdate, Content, ContentKind, JsonMap, Message,
    ReasoningContent,
};
use serde_json::Value;

use crate::contents::is_actionable;

/// The messages of an answer that stopped in the middle, as far as the next request can have them.
///
/// Texts and files stay. A call stays when its arguments are complete; the caller of this function gives it a result. A call of the
/// service stays only with its result, and a reasoning only with its signature: without them, a service refuses the request.
pub(super) fn usable(updates: Vec<ChatResponseUpdate>) -> Vec<Message> {
    let mut messages = match ChatResponse::from_updates(updates) {
        Ok(response) => response.messages,
        Err(error) => {
            tracing::warn!(error = %log_text(&error), "The parts of a stopped answer do not join. The session gets only the question.");
            return Vec::new();
        }
    };
    let contents = || messages.iter().flat_map(|message| &message.contents);
    let ids = |is_result: bool| -> HashSet<String> {
        let sides = contents().filter_map(side);
        let own = sides.filter(|(is_own, _)| *is_own == is_result);
        own.map(|(_, id)| id.to_owned()).collect()
    };
    let (asked, answered) = (ids(false), ids(true));
    for message in &mut messages {
        message.contents.retain(|content| match side(content) {
            Some((true, id)) => asked.contains(id),
            Some((false, id)) => {
                answered.contains(id) || is_actionable(content) && has_all_arguments(content)
            }
            None => is_whole(content),
        });
    }
    messages.retain(|message| !message.contents.is_empty());
    messages
}

/// Says for a call `false` and for a result `true`, and gives its `call_id`.
fn side(content: &Content) -> Option<(bool, &str)> {
    let (is_result, id) = match &content.kind {
        ContentKind::FunctionCall(call) => (false, Some(&call.call_id)),
        ContentKind::McpCall(call) => (false, Some(&call.call_id)),
        ContentKind::SearchCall(call) => (false, Some(&call.call_id)),
        ContentKind::ComputerCall(call) => (false, Some(&call.call_id)),
        ContentKind::ShellCall(call) => (false, call.call_id.as_ref()),
        ContentKind::CodeInterpreterCall(call) => (false, call.call_id.as_ref()),
        ContentKind::FunctionResult(result) => (true, Some(&result.call_id)),
        ContentKind::McpResult(result) => (true, Some(&result.call_id)),
        ContentKind::SearchResult(result) => (true, Some(&result.call_id)),
        ContentKind::ComputerResult(result) => (true, Some(&result.call_id)),
        ContentKind::ShellResult(result) => (true, result.call_id.as_ref()),
        ContentKind::CodeInterpreterResult(result) => (true, result.call_id.as_ref()),
        _ => return None,
    };
    Some((is_result, id.map_or("", String::as_str)))
}

/// A model writes the arguments as the text of a JSON object. The start of such a text is never an object itself.
fn has_all_arguments(content: &Content) -> bool {
    let arguments = content.as_function_call().map(|call| &call.arguments);
    match arguments {
        Some(Some(Arguments::Map(_))) => true,
        Some(Some(Arguments::Text(text))) => serde_json::from_str::<JsonMap>(text).is_ok(),
        _ => false,
    }
}

/// True for a part that says something without its end.
fn is_whole(content: &Content) -> bool {
    match &content.kind {
        // A service refuses a text of spaces.
        ContentKind::Text(text) => !text.text.trim().is_empty(),
        ContentKind::Reasoning(reasoning) => is_signed(content, reasoning),
        ContentKind::Data(_)
        | ContentKind::Uri(_)
        | ContentKind::HostedFile(_)
        | ContentKind::HostedVectorStore(_) => true,
        _ => false,
    }
}

fn is_signed(content: &Content, reasoning: &ReasoningContent) -> bool {
    let own = reasoning.protected_data.as_deref();
    let old = content.additional_properties.get("encrypted_content");
    own.or(old.and_then(Value::as_str))
        .is_some_and(|data| !data.is_empty())
}
