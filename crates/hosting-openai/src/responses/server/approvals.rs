//! Answers of a person to the question whether a call may run.
//!
//! The caller sends only the id of the question and yes or no. The call comes from the session, so nobody can approve another call than
//! the one that the person saw.

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_core::types::{Content, ContentKind, JsonMap, Message, Result};
use agent_framework_engine::pending_approval_ids;
use agent_framework_hosting::{HostError, HostResult};

/// The questions that went to the caller and have no answer yet. An agent that keeps no record of its own needs it.
const ASKED: &str = "hosting_openai.approvals";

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
    for answer in answers {
        let ContentKind::ApprovalResponse(answer) = &mut answer.kind else {
            continue;
        };
        let question = asked.remove(&answer.id);
        // Two answers to one question do not fit either.
        if !pending.remove(&answer.id) && question.is_none() {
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
    Ok(())
}

/// Remembers the questions in these contents.
pub(super) fn remember(session: &Session, contents: &[Content]) -> Result<()> {
    for content in contents {
        if let Some(question) = content.as_approval_request() {
            let (id, question) = (question.id.clone(), content.to_json());
            session.update(ASKED, |asked: &mut Asked| asked.insert(id, question))?;
        }
    }
    Ok(())
}
