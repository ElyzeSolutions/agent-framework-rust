//! Questions about the parts of a message.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, FunctionCall, Message};

use crate::approvals::CallRef;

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

/// True for the result of a tool or of the computer of the caller.
pub(crate) fn is_result(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::FunctionResult(_) | ContentKind::ComputerResult(_)
    )
}

/// Why the model client could not read a call. Its arguments are not the ones of the model, so no tool may get them.
pub(crate) fn unreadable(call: &Content) -> Option<&str> {
    call.as_function_call()?.exception.as_deref()
}

/// The framework id of a call or a result.
pub(crate) fn id_of(content: &Content) -> Option<&str> {
    match &content.kind {
        ContentKind::FunctionCall(call) => call.id.as_deref(),
        ContentKind::FunctionResult(result) => result.id.as_deref(),
        _ => None,
    }
}

/// Gives a result the framework id of its call, when it has none.
pub(crate) fn give_id(result: &mut Content, id: Option<&str>) {
    let own = match &mut result.kind {
        ContentKind::FunctionResult(result) => &mut result.id,
        ContentKind::ComputerResult(result) => &mut result.id,
        _ => return,
    };
    if own.is_none() {
        *own = id.map(str::to_owned);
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

/// The names of the ids in the JSON form of a question. The Python version writes and reads them too.
const CALL_ID: &str = "call_id";
const ID: &str = "id";

/// Gives a question of a tool the ids of its call, so that the answer finds the call. Only calls and results have fields for them,
/// so another part carries them in its JSON form.
pub(crate) fn mark_question(question: &mut Content, call_id: &str, id: &str) {
    let mut json = question.to_json();
    json.insert(CALL_ID.to_owned(), call_id.into());
    let own = json.get(ID).and_then(serde_json::Value::as_str);
    if own.is_none_or(str::is_empty) {
        json.insert(ID.to_owned(), id.into());
    }
    if let Ok(mut marked) = Content::from_json(json) {
        marked.raw = std::mem::take(&mut question.raw);
        *question = marked;
    }
}

/// The `call_id` and the framework id of the call that asked this question. A consent is no such question: its call has a result
/// already.
pub(crate) fn question_ids(question: &Content) -> Option<(String, Option<String>)> {
    if !question.user_input_request || matches!(question.kind, ContentKind::ConsentRequest(_)) {
        return None;
    }
    let json = question.to_json();
    let text = |name: &str| Some(json.get(name)?.as_str()?.to_owned());
    Some((text(CALL_ID)?, text(ID)))
}

/// The result that answers a question of a tool, or a call that the host runs. `None`: the part names no call.
#[must_use]
pub fn answer_to(request: &Content, answer: impl Into<String>) -> Option<Content> {
    let call = CallRef::of(request);
    let mut result = Content::function_result(call.call_id?, answer.into());
    if let Some(body) = result.as_function_result_mut() {
        body.id = call.id;
    }
    Some(result)
}

/// The calls of an answer that have no result yet, in the order of the model.
///
/// A provider can use a `call_id` again. So a result closes the call that its framework id names. A result without such an id closes the
/// earliest call before it that is still open. A result with an id that no call has closes only a call without an id.
pub(crate) fn open_calls(messages: &[Message]) -> Vec<Content> {
    let mut calls: Vec<One<'_>> = Vec::new();
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    let mut by_call: HashMap<&str, VecDeque<usize>> = HashMap::new();
    let mut without_id: HashMap<&str, VecDeque<usize>> = HashMap::new();
    let mut unnamed = Vec::new();
    let contents = messages.iter().flat_map(|message| &message.contents);
    for (place, content) in contents.enumerate() {
        if let Some(result) = content.as_function_result() {
            let named = result.id.as_deref().and_then(|id| by_id.get(id));
            let named = named.and_then(|index| calls.get_mut(*index));
            match named.filter(|call| call.call_id == result.call_id) {
                Some(call) => call.is_open = false,
                None => unnamed.push((place, result)),
            }
        } else if let Some(call) = content.as_function_call() {
            if let Some(id) = call.id.as_deref() {
                if by_id.contains_key(id) {
                    continue;
                }
                by_id.insert(id, calls.len());
            } else {
                let same = without_id.entry(&call.call_id).or_default();
                same.push_back(calls.len());
            }
            by_call
                .entry(&call.call_id)
                .or_default()
                .push_back(calls.len());
            calls.push(One {
                place,
                content,
                call_id: &call.call_id,
                is_open: true,
            });
        }
    }
    for (place, result) in unnamed {
        let known = if result.id.is_some() {
            &mut without_id
        } else {
            &mut by_call
        };
        let Some(same) = known.get_mut(result.call_id.as_str()) else {
            continue;
        };
        while let Some(call) = same.front().and_then(|index| calls.get_mut(*index)) {
            if call.is_open && call.place > place {
                break;
            }
            same.pop_front();
            if std::mem::take(&mut call.is_open) {
                break;
            }
        }
    }
    let open = calls.into_iter().filter(|call| call.is_open);
    let open = open.map(|call| call.content);
    open.filter(|call| is_actionable(call)).cloned().collect()
}

/// A call in [`open_calls`].
struct One<'a> {
    place: usize,
    content: &'a Content,
    call_id: &'a str,
    is_open: bool,
}

/// All parts of some messages.
pub(crate) fn all<'a>(
    messages: impl IntoIterator<Item = &'a Arc<Message>>,
) -> impl Iterator<Item = &'a Content> {
    messages.into_iter().flat_map(|message| &message.contents)
}
