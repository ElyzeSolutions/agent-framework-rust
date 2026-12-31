//! What the caller sends in a turn.

use agent_framework_core::types::{
    Arguments, Content, Error, JsonMap, Letters, Message, Role, spaced_json,
};
use agent_framework_harness::approval::{always_approve_tool, always_approve_tool_with_arguments};
use serde_json::Value;
use versus::{Approval, Decision, Turn};

use crate::Failure;
use crate::options::read;

/// The messages of a turn: results of the host, decisions, and then the text.
pub(crate) fn messages(turn: &Turn, requests: &[Content]) -> Result<Vec<Message>, Failure> {
    let mut messages = Vec::new();
    let results = turn.host_results.iter();
    let results: Vec<_> = results
        .map(|entry| Content::function_result(&entry.call, entry.result.clone()))
        .collect();
    if !results.is_empty() {
        messages.push(Message::tool(results));
    }
    let decisions = turn.approvals.iter().map(|entry| decide(entry, requests));
    let decisions = decisions.collect::<Result<Vec<_>, _>>()?;
    if !decisions.is_empty() {
        messages.push(Message::new(Role::USER, decisions));
    }
    match &turn.input {
        None => {}
        Some(Value::String(text)) => messages.push(Message::user(text)),
        Some(Value::Array(list)) => messages.extend(read_messages(list)?),
        Some(other) => return Err(format!("no input: {other}")),
    }
    Ok(messages)
}

/// Messages with a role and a text or contents.
pub(crate) fn read_messages(list: &[Value]) -> Result<Vec<Message>, Failure> {
    let read_one = |value: &Value| {
        let mut entry: JsonMap = read(value)?;
        let role = entry.remove("role").unwrap_or_default();
        let contents = match entry.remove("text") {
            Some(Value::String(text)) => vec![Content::text(text)],
            _ => contents(entry.remove("contents").unwrap_or_default())?,
        };
        Ok(Message::new(read(&role)?, contents))
    };
    list.iter().map(read_one).collect()
}

/// Contents in the JSON form of the framework.
pub(crate) fn contents(json: Value) -> Result<Vec<Content>, Failure> {
    Content::list_from_json(json).map_err(failed)
}

/// The answer of a person. A change of the scenario makes a decision that the framework must refuse.
fn decide(entry: &Approval, requests: &[Content]) -> Result<Content, Failure> {
    let request = requests.get(entry.request);
    let mut content = request
        .cloned()
        .ok_or_else(|| format!("the run made no approval request {}", entry.request))?;
    let request = content
        .as_approval_request_mut()
        .ok_or("this is no approval request")?;
    if let Some(changed) = &entry.changed_arguments {
        let call = request.function_call.as_function_call_mut();
        let call = call.ok_or("only the arguments of a function can change")?;
        let changed = Value::Object(changed.clone());
        call.arguments = Some(Arguments::Text(spaced_json(
            &changed,
            Letters::Ascii,
            false,
        )));
    }
    if let Some(forged) = &entry.forged_id {
        request.id.clone_from(forged);
        if let Some(call) = request.function_call.as_function_call_mut() {
            call.id = Some(forged.clone());
        }
    }
    match entry.decision {
        Decision::Approve => content.to_approval_response(true).map_err(failed),
        Decision::Refuse => content.to_approval_response(false).map_err(failed),
        Decision::ApproveToolAlways => always_approve_tool(&content, None).map_err(failed),
        Decision::ApproveArgumentsAlways => {
            always_approve_tool_with_arguments(&content, None).map_err(failed)
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "it is the function of `map_err`"
)]
fn failed(error: Error) -> Failure {
    error.to_string()
}
