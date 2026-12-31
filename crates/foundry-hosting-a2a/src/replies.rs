//! The decisions of the caller.

use std::collections::BTreeSet;

use agent_framework_a2a::protocol::{Message, PartContent};
use agent_framework_core::Session;
use agent_framework_core::types::{Content, Result};
use agent_framework_foundry_hosting::{
    ApprovalReply, InvalidHostedRequest, bind_approvals, unanswered_approvals,
};
use serde_json::Value;

use crate::asks::APPROVAL_TASK;

pub(crate) const HELP: &str = r#"Answer with one data part {"responses": {"<request_id>": {"approved": true}}} that decides every pending request."#;
const SUPERSEDED: &str =
    "This task's approval requests were superseded by a later task in the same context.";

/// What the message is for the task.
pub(crate) enum Decisions {
    /// Each open question has its answer.
    Complete(Vec<Content>),
    /// The task goes on waiting, and the caller gets this text.
    Refused(String),
    /// Nobody can answer the questions of this task any more.
    Superseded(&'static str),
}

/// Reads the decisions of a message. `Err` has the text for the caller.
fn read(message: &Message) -> Result<Vec<ApprovalReply>, String> {
    let help = || HELP.to_owned();
    let mut replies = Vec::new();
    let mut known = BTreeSet::new();
    for part in &message.parts {
        let PartContent::Data(value) = &part.content else {
            return Err(format!(
                "The task is waiting for approval decisions. {HELP}"
            ));
        };
        let responses = value.as_object().filter(|value| value.len() == 1);
        let responses = responses.and_then(|value| value.get("responses")?.as_object());
        for (id, decision) in responses.ok_or_else(help)? {
            let decision = decision.as_object().filter(|decision| decision.len() == 1);
            let approved = decision.and_then(|decision| decision.get("approved")?.as_bool());
            if id.is_empty() || approved.is_none() {
                return Err(help());
            }
            if !known.insert(id) {
                return Err("Duplicate approval replies are not allowed.".to_owned());
            }
            replies.push(ApprovalReply {
                id: id.clone(),
                approved,
            });
        }
    }
    if replies.is_empty() {
        return Err(help());
    }
    Ok(replies)
}

/// Checks the message against the open questions of the session, before the agent sees it. The caller only decides. The calls come from
/// the session.
pub(crate) fn bind(session: &Session, task_id: &str, message: &Message) -> Result<Decisions> {
    // Only this file writes the value as a text. Something else there means the same as nothing.
    let owner = session.get::<Value>(APPROVAL_TASK).ok().flatten();
    let is_owner = owner.is_some_and(|owner| owner == task_id);
    if !is_owner || unanswered_approvals(session)?.is_empty() {
        return Ok(Decisions::Superseded(SUPERSEDED));
    }
    let replies = match read(message) {
        Ok(replies) => replies,
        Err(text) => return Ok(Decisions::Refused(text)),
    };
    match bind_approvals(session, &replies) {
        Ok(decisions) => Ok(Decisions::Complete(decisions)),
        Err(error) => match InvalidHostedRequest::find(&error) {
            Some(refusal) => Ok(Decisions::Refused(format!("{refusal} {HELP}"))),
            None => Err(error),
        },
    }
}
