//! Answers of a person to the question whether a call may run.
//!
//! The caller sends only the id of the question and yes or no. The call comes from the session, so nobody can approve another call than
//! the one that the person saw.
//!
//! Two requests can go on after one answer, and then the open questions are in both sessions. So a question is closed in one place for
//! all of them: in the session of the answer that asked it.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::Session;
use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, JsonMap, Message, Result,
};
use agent_framework_engine::pending_approval_ids;
use agent_framework_hosting::{HostError, HostResult};
use serde::{Deserialize, Serialize};

/// The questions that went to the caller and have no answer yet. An agent that keeps no record of its own needs it.
const ASKED: &str = "_hosting_openai.questions";
/// The questions of this session that have their answer in a branch.
const ANSWERED: &str = "_hosting_openai.answered";

/// An open question.
#[derive(Clone, Serialize, Deserialize)]
struct Question {
    content: JsonMap,
    /// The id of the session that has the question first.
    from: String,
}

type Asked = BTreeMap<String, Question>;

/// The questions that a request answers, below the id of the session that asked them.
pub(super) type Origins = BTreeMap<String, Vec<String>>;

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
///
/// `older` is the session that this one is a copy of. The questions must then be closed where they come from: see [`close`].
pub(super) fn bind(
    session: &Session,
    messages: &mut [Message],
    older: Option<&str>,
) -> HostResult<Origins> {
    let mut origins = Origins::new();
    if older.is_some() {
        // It says something about the questions of the older session.
        session.remove(ANSWERED);
    }
    let mut answers = answers(messages).peekable();
    if answers.peek().is_none() {
        return Ok(origins);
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
        let is_open = pending.remove(&answer.id) || question.is_some();
        if !is_open {
            return Err(mismatch(&answer.id));
        }
        let (content, from) = question
            .map(|question| (question.content, question.from))
            .unzip();
        if let Some(older) = older {
            let from = from.unwrap_or_else(|| older.to_owned());
            origins.entry(from).or_default().push(answer.id.clone());
        }
        let content = content.map(Content::from_json).transpose();
        answer.function_call = content
            .map_err(failed)?
            .and_then(|content| match content.kind {
                ContentKind::ApprovalRequest(question) => Some(question.function_call),
                _ => None,
            });
    }
    session.set(ASKED, asked);
    Ok(origins)
}

/// Closes questions in the session that asked them. It is an error when another branch was faster.
///
/// The caller holds the turn of this session, and saves it before the run begins.
pub(super) fn close(session: &Session, ids: Vec<String>) -> HostResult<()> {
    let failed = |error| HostError::from_run(&error);
    let mut used: BTreeSet<String> = session.get(ANSWERED).map_err(failed)?.unwrap_or_default();
    for id in ids {
        if used.contains(&id) {
            return Err(mismatch(&id));
        }
        used.insert(id);
    }
    session.set(ANSWERED, used);
    Ok(())
}

/// The error when the session that asked is gone: then nobody knows if another branch has the answer.
pub(super) fn gone(ids: &[String]) -> HostError {
    mismatch(ids.first().map_or("", String::as_str))
}

/// Remembers the questions in these contents.
///
/// `from` is the id of this session. An id of an open question cannot come again with another call: the person could answer the first question and run the second call.
pub(super) fn remember(session: &Session, from: &str, contents: &[Content]) -> Result<()> {
    for content in contents {
        let Some(question) = content.as_approval_request() else {
            continue;
        };
        let (id, question) = (question.id.clone(), content.to_json());
        let is_other = session.update(ASKED, |asked: &mut Asked| {
            let open = asked.entry(id).or_insert_with(|| Question {
                content: question.clone(),
                from: from.to_owned(),
            });
            open.content.get("function_call") != question.get("function_call")
        })?;
        if is_other {
            let text = "The agent used the id of an open question for another one.";
            return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
        }
    }
    Ok(())
}
