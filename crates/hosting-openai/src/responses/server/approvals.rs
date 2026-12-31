//! Answers of a person to the question whether a call may run.
//!
//! The caller sends only the id of the question and yes or no. The call comes from the session, so nobody can approve another call than
//! the one that the person saw.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::Session;
use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, JsonMap, Message, Result,
};
use agent_framework_engine::pending_approval_ids;
use agent_framework_hosting::{HostError, HostResult};

/// The questions that went to the caller and have no answer yet. An agent that keeps no record of its own needs it.
const ASKED: &str = "_hosting_openai.approvals";
/// The questions of an older answer that got their answer in a branch. Another branch cannot answer them again, so nobody runs an
/// approved call two times.
const ANSWERED: &str = "_hosting_openai.answered";

type Asked = BTreeMap<String, JsonMap>;

fn mismatch(id: &str) -> HostError {
    HostError::invalid(format!(
        "Function approval response '{id}' does not match a pending approval request for this session."
    ))
    .with_param("input")
}

fn answers(messages: &mut [Message]) -> impl Iterator<Item = &mut Content> {
    let contents = messages
        .iter_mut()
        .flat_map(|message| &mut message.contents);
    contents.filter(|content| matches!(content.kind, ContentKind::ApprovalResponse(_)))
}

/// The error when there is no session: then no question can wait.
pub(super) fn check_without_session(messages: &mut [Message]) -> HostResult<()> {
    let first = answers(messages).next();
    let id = first.and_then(|answer| {
        answer
            .as_approval_response()
            .map(|answer| answer.id.clone())
    });
    id.map_or(Ok(()), |id| Err(mismatch(&id)))
}

/// Checks that each answer belongs to an open question of this session, and gives it the call of the question.
pub(super) fn bind(session: &Session, messages: &mut [Message]) -> HostResult<()> {
    let mut answers = answers(messages).peekable();
    if answers.peek().is_none() {
        return Ok(());
    }
    let failed = |error| HostError::from_run(&error);
    let mut pending = pending_approval_ids(session).map_err(failed)?;
    let mut asked: Asked = session.get(ASKED).map_err(failed)?.unwrap_or_default();
    let used: BTreeSet<String> = session.get(ANSWERED).map_err(failed)?.unwrap_or_default();
    for answer in answers {
        let ContentKind::ApprovalResponse(answer) = &mut answer.kind else {
            continue;
        };
        let question = asked.remove(&answer.id);
        // Two answers to one question do not fit either.
        let is_open = pending.remove(&answer.id) || question.is_some();
        if !is_open || used.contains(&answer.id) {
            return Err(mismatch(&answer.id));
        }
        let question = question
            .map(Content::from_json)
            .transpose()
            .map_err(failed)?;
        answer.function_call = question.and_then(|question| match question.kind {
            ContentKind::ApprovalRequest(question) => Some(question.function_call),
            _ => None,
        });
    }
    session.set(ASKED, asked);
    // This session is a new branch or the only one.
    session.remove(ANSWERED);
    Ok(())
}

/// Whether these messages answer a question.
pub(super) fn has_answers(messages: &mut [Message]) -> bool {
    answers(messages).next().is_some()
}

/// Remembers in the session of an older answer that a branch answers these questions.
pub(super) fn close(session: &Session, messages: &mut [Message]) -> Result<()> {
    let ids = answers(messages).filter_map(|answer| answer.as_approval_response());
    let ids: Vec<_> = ids.map(|answer| answer.id.clone()).collect();
    session.update(ANSWERED, |used: &mut BTreeSet<String>| used.extend(ids))
}

/// Remembers the questions in these contents.
///
/// An id of an open question cannot come again with another call: the person could answer the first question and run the second call.
pub(super) fn remember(session: &Session, contents: &[Content]) -> Result<()> {
    for content in contents {
        let Some(question) = content.as_approval_request() else {
            continue;
        };
        let (id, question) = (question.id.clone(), content.to_json());
        let is_other = session.update(ASKED, |asked: &mut Asked| {
            let open = asked.entry(id).or_insert_with(|| question.clone());
            open.get("function_call") != question.get("function_call")
        })?;
        if is_other {
            let text = "The agent used the id of an open question for another one.";
            return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
        }
    }
    Ok(())
}
