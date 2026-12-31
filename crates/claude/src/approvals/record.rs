//! What the session keeps about a call that waits. The record is the only authority: an answer of the caller is a claim about it.

use agent_framework_core::types::{
    ApprovalResponse, Arguments, Content, ContentKind, Error, ErrorKind, FunctionCall, JsonMap,
    Message, Result,
};
use agent_framework_core::{Session, keys};
use agent_framework_engine::pending_approvals;
use serde_json::Value;
use uuid::Uuid;

use crate::tools::{full_name, own_name};

const PENDING: &str = "pending_approval_requests";
/// The server of a call that Claude Code runs itself. It is also the mark of our requests, with the id of the conversation: another
/// agent can use the same session.
const CLAUDE_CODE: &str = "claude_code";

/// The call that waited, and what the person said.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decision {
    /// The id that Claude Code uses for the call. Another call can have it later, so it alone says nothing.
    pub(crate) call_id: String,
    /// The name that Claude Code uses.
    pub(crate) name: String,
    pub(crate) input: JsonMap,
    /// `None`: the person said nothing about it.
    pub(crate) approved: Option<bool>,
}

/// The input of a run after its answers were taken out.
#[derive(Debug, Default)]
pub(crate) struct Answers {
    pub(crate) messages: Vec<Message>,
    pub(crate) decision: Option<Decision>,
}

/// Takes the answers of the person out of the input, and the request that they belong to out of the session.
///
/// When the input goes on without an answer, the call that waited is over, because Claude Code can go on only after it.
///
/// # Errors
///
/// The input has only answers, and none of them belongs to a request that waits, or two answers contradict each other. Then nothing
/// changes.
pub(crate) fn take_answers(input: Vec<Message>, session: Option<&Session>) -> Result<Answers> {
    let mut messages = Vec::with_capacity(input.len());
    let mut responses = Vec::new();
    for mut message in input {
        let count = message.contents.len();
        message.contents.retain(|content| match &content.kind {
            ContentKind::ApprovalResponse(response) => {
                responses.push(response.clone());
                false
            }
            // An old request is no news for Claude.
            ContentKind::ApprovalRequest(_) => false,
            _ => true,
        });
        if count == 0 || !message.contents.is_empty() {
            messages.push(message);
        }
    }
    let waiting = match session {
        // The caller has no session, so nothing can wait for this answer.
        None => None,
        Some(session) => {
            let conversation = mark(session);
            let mut all = pending_approvals(session)?.into_values();
            all.find(|request| {
                request.additional_properties.get(CLAUDE_CODE) == Some(&conversation)
            })
        }
    };
    let call = waiting.as_ref().and_then(waiting_call);
    let approved = match &call {
        Some((id, _)) => approval(&responses, id)?,
        None => None,
    };
    let is_ours = |id: &str| call.as_ref().is_some_and(|(known, _)| known == id);
    let refused = responses.iter().filter(|one| !is_ours(&one.id)).count();
    if refused > 0 {
        // Safe in a log: `refused` is a number.
        tracing::warn!(
            "Ignored {refused} approval responses that match no request that waits in the session."
        );
    }
    if approved.is_none() && messages.is_empty() && !responses.is_empty() {
        let text = "The approval response matches no approval request that waits in the session.";
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    if let Some(session) = session.filter(|_| waiting.is_some()) {
        // Before anything runs, so that no second run can use the same answer.
        clear(session)?;
    }
    let decision = call.map(|(_, call)| Decision {
        call_id: call.call_id.clone(),
        name: if call.hosted {
            call.name.clone()
        } else {
            full_name(&call.name)
        },
        input: call.arguments.as_ref().map_or_default(Arguments::to_map),
        approved,
    });
    Ok(Answers { messages, decision })
}

/// The conversation of a request. A session that goes on with another one does not take the answers of this one.
fn mark(session: &Session) -> Value {
    session.service_id().unwrap_or(Value::Bool(true))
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

/// The question for the person about a call that Claude Code laid aside.
///
/// It has an id of its own. Claude Code can use the id of a call again, and then an old answer would allow the new call.
pub(crate) fn request(session: &Session, call_id: &str, name: &str, input: JsonMap) -> Content {
    let own = own_name(name);
    let id = Uuid::new_v4().to_string();
    let mut call = FunctionCall::new(call_id, own.unwrap_or(name), input);
    call.id = Some(id.clone());
    if own.is_none() {
        call.hosted = true;
        call.server_name = Some(CLAUDE_CODE.to_owned());
    }
    let mut request = Content::approval_request(id, call);
    let mark = (CLAUDE_CODE.to_owned(), mark(session));
    request.additional_properties.extend([mark]);
    request
}

/// Keeps the request until the answer. Only one call of Claude Code can wait.
pub(crate) fn keep(session: &Session, request: &Content) -> Result<()> {
    let request = serde_json::to_value(request).map_err(Error::other)?;
    change(session, |pending| {
        pending.retain(|known| !is_ours(known));
        pending.push(request);
    })
}

fn clear(session: &Session) -> Result<()> {
    change(session, |pending| {
        pending.retain(|request| !is_ours(request));
    })
}

fn is_ours(request: &Value) -> bool {
    let properties = request.get("additional_properties");
    properties.is_some_and(|all| all.get(CLAUDE_CODE).is_some())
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
