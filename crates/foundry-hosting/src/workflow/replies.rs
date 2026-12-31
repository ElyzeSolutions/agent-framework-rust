//! Checks what a turn gives to the workflow, before the turn takes the conversation.

use std::collections::{BTreeMap, HashSet};

use agent_framework_core::types::{Content, ContentKind, Error, Result};
use agent_framework_workflows::{DataValue, RequestInfo, Workflow, WorkflowCheckpoint};

use crate::InvalidHostedRequest;

fn refused(text: &str) -> Error {
    InvalidHostedRequest::continuation(text).into()
}

fn mistake(text: &str) -> Error {
    InvalidHostedRequest::turn(text).into()
}

/// A new input counts only when nothing else waits.
pub(super) fn check_input(
    workflow: &Workflow,
    checkpoint: Option<&WorkflowCheckpoint>,
    input: &DataValue,
) -> Result<()> {
    if checkpoint.is_some_and(|one| !one.pending_request_info_events.is_empty()) {
        return Err(refused(
            "This workflow is awaiting replies; do not replace them with new input.",
        ));
    }
    if checkpoint.is_some_and(|one| one.messages.values().any(|list| !list.is_empty())) {
        return Err(refused(
            "The workflow is still in flight; new input cannot replace its checkpoint.",
        ));
    }
    let start = workflow.graph().executor(workflow.start_id());
    if start.is_some_and(|start| start.can_take(input)) {
        return Ok(());
    }
    Err(mistake(
        "The workflow parser's input does not match the start executor's type.",
    ))
}

/// Answers count only for the questions that are open now, and only all together. The workflow must have the checkpoint already.
pub(super) fn check_replies(
    workflow: &Workflow,
    pending: &BTreeMap<String, RequestInfo>,
    replies: &BTreeMap<String, DataValue>,
) -> Result<()> {
    if pending.is_empty() || !pending.keys().eq(replies.keys()) {
        return Err(refused(
            "Workflow replies must answer exactly the complete pending request batch.",
        ));
    }
    let mut seen = HashSet::new();
    for (request, (id, reply)) in pending.values().zip(replies) {
        let question = request.data.get::<Content>();
        let answer = reply.get::<Content>();
        if question.is_some()
            && let Some(key) = answer.as_ref().and_then(answered)
            && !seen.insert(key)
        {
            return Err(refused(
                "Duplicate workflow reply authority is not allowed.",
            ));
        }
        let is_computer_call = question.as_ref().is_some_and(is_computer);
        if let Some(question) = &question {
            check_content(question, answer.as_ref())?;
        }
        // The text of the workflow is about its own parts, so the caller gets the one of the host.
        workflow.check_open_answer(id, reply).map_err(|_| {
            mistake(if is_computer_call {
                "The computer reply does not match its pending computer call."
            } else {
                "A workflow reply does not match its pending request type."
            })
        })?;
    }
    Ok(())
}

fn is_computer(question: &Content) -> bool {
    question.as_computer_call().is_some()
}

/// What an answer is for: its kind, and the id of the call or of the question.
fn answered(answer: &Content) -> Option<(&'static str, String)> {
    let (kind, id) = match &answer.kind {
        ContentKind::ApprovalResponse(response) => ("approval", &response.id),
        ContentKind::FunctionResult(result) => ("function", &result.call_id),
        ContentKind::ComputerResult(result) => ("computer", &result.call_id),
        _ => return None,
    };
    Some((kind, id.clone()))
}

fn check_content(question: &Content, answer: Option<&Content>) -> Result<()> {
    match &question.kind {
        ContentKind::ApprovalRequest(request) => {
            let answer = answer.and_then(Content::as_approval_response);
            let fits = answer.is_some_and(|answer| {
                answer.id == request.id
                    && answer.function_call.as_ref() == Some(&request.function_call)
            });
            fits.then_some(()).ok_or_else(|| {
                refused("The approval decision does not match its exact pending function call.")
            })
        }
        ContentKind::FunctionCall(call) => {
            let result = answer.and_then(Content::as_function_result);
            let fits = result.is_some_and(|result| result.call_id == call.call_id);
            fits.then_some(())
                .ok_or_else(|| refused("The function result does not match its pending call."))
        }
        ContentKind::ComputerCall(_) if answer.is_none() => {
            Err(mistake("A computer reply must be typed Content."))
        }
        _ => Ok(()),
    }
}
