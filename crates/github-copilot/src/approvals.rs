//! What the session keeps about the questions that wait. The record is the only authority: an answer of the caller is a claim about it.

use std::collections::HashSet;

use agent_framework_core::types::{
    ApprovalResponse, Arguments, Content, ContentKind, Error, ErrorKind, FunctionCall, JsonMap,
    Message, Result,
};
use agent_framework_core::{Session, keys};
use agent_framework_engine::pending_approvals;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::events::text;

const PENDING: &str = "pending_approval_requests";
/// The server of what Copilot does itself. It is also the mark of our requests, with the id of the conversation: another agent can use
/// the same session.
const COPILOT: &str = "github_copilot";
/// The id that Copilot uses for a question. It stands in the request, because the request has an id of its own.
const QUESTION: &str = "github_copilot_request";

/// A question that waited, and what the person said.
#[derive(Debug, Clone)]
pub(crate) struct Decision {
    /// The id of the approval request.
    pub(crate) id: String,
    /// The id that Copilot uses for the question. Another question can have it later, so it alone says nothing.
    pub(crate) question: String,
    pub(crate) call: FunctionCall,
    /// `None`: the person said nothing about it and sent a new message.
    pub(crate) approved: Option<bool>,
}

/// The input of a run after its answers were taken out.
#[derive(Debug, Default)]
pub(crate) struct Answers {
    pub(crate) messages: Vec<Message>,
    pub(crate) decisions: Vec<Decision>,
    /// The questions that still wait.
    pub(crate) left: Vec<Content>,
}

/// Takes the answers of the person out of the input, and finds the questions that they belong to.
///
/// A new message is also an answer: Copilot can go on only when no question waits.
///
/// # Errors
///
/// The input has only answers, and none of them belongs to a question that waits, or two answers contradict each other.
pub(crate) fn take_answers(
    input: Vec<Message>,
    session: Option<&Session>,
    conversation: Option<&str>,
) -> Result<Answers> {
    let mut answers = Answers::default();
    let mut responses: Vec<ApprovalResponse> = Vec::new();
    for mut message in input {
        let count = message.contents.len();
        message.contents.retain(|content| match &content.kind {
            ContentKind::ApprovalResponse(response) => {
                responses.push(response.clone());
                false
            }
            // An old question is no news for Copilot.
            ContentKind::ApprovalRequest(_) => false,
            _ => true,
        });
        if count == 0 || !message.contents.is_empty() {
            answers.messages.push(message);
        }
    }
    let waiting = match session.zip(conversation) {
        // The caller has no session, so nothing can wait for this answer.
        None => Vec::new(),
        Some((session, conversation)) => {
            let all = pending_approvals(session)?.into_values();
            all.filter(|request| belongs(request, conversation))
                .collect()
        }
    };
    let is_over = !answers.messages.is_empty();
    let mut used = HashSet::new();
    for request in waiting {
        let Some((id, call)) = waiting_call(&request) else {
            continue;
        };
        let approved = approval(&responses, &id)?;
        if approved.is_some() {
            used.insert(id.clone());
        } else if !is_over {
            answers.left.push(request);
            continue;
        }
        answers.decisions.push(Decision {
            id,
            question: question_id(&request).unwrap_or_default().to_owned(),
            call,
            approved,
        });
    }
    let refused = responses.iter().filter(|one| !used.contains(&one.id));
    let refused = refused.count();
    if refused > 0 {
        // Safe in a log: `refused` is a number.
        tracing::warn!(
            "Ignored {refused} approval responses that match no request that waits in the session."
        );
    }
    if !is_over && used.is_empty() && !responses.is_empty() {
        let text = "The approval response matches no approval request that waits in the session.";
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    Ok(answers)
}

fn belongs(request: &Content, conversation: &str) -> bool {
    let mark = request.additional_properties.get(COPILOT);
    mark.and_then(Value::as_str) == Some(conversation)
}

fn waiting_call(request: &Content) -> Option<(String, FunctionCall)> {
    let request = request.as_approval_request()?;
    let call = request.function_call.as_function_call()?;
    Some((request.id.clone(), call.clone()))
}

/// What the person said about the request with this id.
fn approval(responses: &[ApprovalResponse], id: &str) -> Result<Option<bool>> {
    let mut responses = responses.iter().filter(|response| response.id == id);
    let approved = responses.next().map(|response| response.approved);
    if responses.any(|response| Some(response.approved) != approved) {
        let text = "Two answers to the same approval request contradict each other.";
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    Ok(approved)
}

/// What Copilot wants to do, as a call of a tool. `is_own` says whether a name is the one of a tool of the framework.
///
/// Copilot can leave out the id of the call. Then the call has an empty one.
pub(crate) fn call_of(question: &Value, is_own: impl FnOnce(&str) -> bool) -> FunctionCall {
    let call_id = text(question, "toolCallId").unwrap_or_default();
    let kind = text(question, "kind").unwrap_or("unknown");
    match tool_of(question) {
        Some((name, arguments)) if is_own(name) => FunctionCall::new(call_id, name, arguments),
        _ => {
            let name = text(question, "toolName").filter(|_| kind == "mcp");
            // The person must see everything that Copilot says about it.
            let all = question.as_object().cloned().unwrap_or_default();
            let mut call = FunctionCall::new(call_id, name.unwrap_or(kind), all);
            call.hosted = true;
            let server = text(question, "serverName").unwrap_or(COPILOT);
            call.server_name = Some(server.to_owned());
            call
        }
    }
}

/// The tool that a question is about, when Copilot does not run it itself.
pub(crate) fn tool_of(question: &Value) -> Option<(&str, JsonMap)> {
    let arguments = question.get(arguments_field(question)?);
    let arguments = arguments.and_then(Value::as_object).cloned();
    Some((text(question, "toolName")?, arguments.unwrap_or_default()))
}

/// Where the arguments of a tool are in a question. `None`: the question is about something that Copilot does itself.
pub(crate) fn arguments_field(question: &Value) -> Option<&'static str> {
    match text(question, "kind")? {
        "custom-tool" => Some("args"),
        // This question comes from a hook before the tool.
        "hook" => Some("toolArgs"),
        _ => None,
    }
}

/// The question about a call of a tool of the framework, as Copilot writes it. [`tool_of`] reads it.
pub(crate) fn question_about(name: &str, id: &str, arguments: &JsonMap) -> Value {
    json!({ "kind": "custom-tool", "toolCallId": id, "toolName": name, "args": arguments })
}

/// The question for the person. `question` is the id that Copilot uses for it.
///
/// The request has an id of its own. Copilot can use its id again, and then an old answer would allow the new call.
pub(crate) fn request(question: &str, mut call: FunctionCall, conversation: &str) -> Content {
    let id = Uuid::new_v4().to_string();
    call.id = Some(id.clone());
    let mut request = Content::approval_request(id, call);
    request.additional_properties.extend([
        (COPILOT.to_owned(), conversation.into()),
        (QUESTION.to_owned(), question.into()),
    ]);
    request
}

/// The id that Copilot uses for the question of this request.
pub(crate) fn question_id(request: &Content) -> Option<&str> {
    request.additional_properties.get(QUESTION)?.as_str()
}

/// Whether `one` allows this call: the same tool, the same arguments and the same id. Without an id in the question, the tool and the
/// arguments decide.
pub(crate) fn is_same_call(one: &FunctionCall, name: &str, id: &str, arguments: &JsonMap) -> bool {
    let known = one.arguments.as_ref().map_or_default(Arguments::to_map);
    !one.hosted
        && one.name == name
        && (one.call_id.is_empty() || one.call_id == id)
        && agent_framework_core::same_arguments(&known, arguments)
}

/// Keeps the questions until the answer. No other question of the conversation waits.
pub(crate) fn keep(session: &Session, conversation: &str, requests: &[Content]) -> Result<()> {
    let requests = requests.iter().map(serde_json::to_value);
    let requests = requests
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(Error::other)?;
    change(session, |pending| {
        pending.retain(|known| conversation_of(known) != Some(conversation));
        pending.extend(requests);
    })
}

/// Forgets a question, so that no second run can use the same answer.
pub(crate) fn forget(session: &Session, id: &str) -> Result<()> {
    change(session, |pending| {
        pending.retain(|known| text(known, "id") != Some(id) || conversation_of(known).is_none());
    })
}

fn conversation_of(request: &Value) -> Option<&str> {
    text(request.get("additional_properties")?, COPILOT)
}

/// Changes the list of requests. An empty list, and then an empty record, is not there.
fn change(session: &Session, change: impl FnOnce(&mut Vec<Value>)) -> Result<()> {
    let is_empty = session.update(keys::APPROVALS, |record: &mut JsonMap| {
        let mut pending = match record.remove(PENDING) {
            Some(Value::Array(pending)) => pending,
            _ => Vec::new(),
        };
        change(&mut pending);
        if !pending.is_empty() {
            record.insert(PENDING.to_owned(), pending.into());
        }
        record.is_empty()
    })?;
    if is_empty {
        session.remove(keys::APPROVALS);
    }
    Ok(())
}
