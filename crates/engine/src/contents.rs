//! Questions about the parts of a message.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, FunctionCall, Message};

/// True for a call that this loop must answer: the service did not run it, and nobody else tells about it.
pub(crate) fn is_actionable(content: &Content) -> bool {
    content
        .as_function_call()
        .is_some_and(|call| !call.informational_only && !call.hosted)
}

/// The name in a call.
pub(crate) fn name_of(call: &Content) -> &str {
    call.as_function_call()
        .map_or("", |call| call.name.as_str())
}

/// The framework id of a call or a result.
pub(crate) fn id_of(content: &Content) -> Option<&str> {
    match &content.kind {
        ContentKind::FunctionCall(call) => call.id.as_deref(),
        ContentKind::FunctionResult(result) => result.id.as_deref(),
        _ => None,
    }
}

/// True for an approval request that the service made for a tool of its own, and for the answer to it.
pub(crate) fn is_hosted_approval(content: &Content) -> bool {
    match &content.kind {
        ContentKind::ApprovalRequest(request) => is_hosted_call(&request.function_call),
        ContentKind::ApprovalResponse(response) => response
            .function_call
            .as_deref()
            .is_some_and(is_hosted_call),
        _ => false,
    }
}

/// True for a call that the service runs. Old data has only the name of the server.
pub(crate) fn is_hosted_call(call: &Content) -> bool {
    let label = call.additional_properties.get("server_label");
    call.as_function_call().is_none_or(|call| call.hosted)
        || label
            .and_then(serde_json::Value::as_str)
            .is_some_and(|label| !label.is_empty())
}

/// True for a part that asks for work that nobody does when the tools are off.
pub(crate) fn is_open_work(content: &Content) -> bool {
    is_actionable(content)
        || (content.as_approval_request().is_some() && !is_hosted_approval(content))
}

/// Makes sure that a call has a framework id and a `call_id`. An id of the provider never changes.
pub(crate) fn identify(call: &mut FunctionCall) {
    let id = call.id.get_or_insert_with(new_call_id);
    if call.call_id.is_empty() {
        call.call_id.clone_from(id);
        warn_empty_call_id();
    }
}

/// A new framework id for a call. The provider can repeat its `call_id`, so the loop needs an id of its own.
pub(crate) fn new_call_id() -> String {
    format!("af-call-{}", uuid::Uuid::new_v4().simple())
}

pub(crate) fn warn_empty_call_id() {
    tracing::warn!(
        "a function call had an empty call_id; the framework id takes its place, but the provider should send one"
    );
}

/// The calls of an answer that have no result yet, in the order of the model.
///
/// A result closes the earliest open call before it with the same `call_id`, because a provider can use a `call_id` again.
pub(crate) fn open_calls(messages: &[Message]) -> Vec<Content> {
    let mut calls: Vec<Option<&Content>> = Vec::new();
    let mut open: HashMap<&str, VecDeque<usize>> = HashMap::new();
    let mut seen = HashSet::new();
    for content in messages.iter().flat_map(|message| &message.contents) {
        if let Some(result) = content.as_function_result() {
            let place = open
                .get_mut(result.call_id.as_str())
                .and_then(VecDeque::pop_front);
            if let Some(slot) = place.and_then(|place| calls.get_mut(place)) {
                *slot = None;
            }
        }
        let Some(call) = content
            .as_function_call()
            .filter(|_| is_actionable(content))
        else {
            continue;
        };
        if call.id.as_deref().is_some_and(|id| !seen.insert(id)) {
            continue;
        }
        open.entry(&call.call_id)
            .or_default()
            .push_back(calls.len());
        calls.push(Some(content));
    }
    calls.into_iter().flatten().cloned().collect()
}

/// All parts of some messages.
pub(crate) fn all<'a>(
    messages: impl IntoIterator<Item = &'a Arc<Message>>,
) -> impl Iterator<Item = &'a Content> {
    messages.into_iter().flat_map(|message| &message.contents)
}
