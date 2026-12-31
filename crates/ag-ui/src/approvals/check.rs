//! Checks the decisions of a person before anything changes.

use std::collections::HashSet;

use super::book::Book;
use super::model::{
    Approval, ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalStatus,
    ApprovalThread, QuestionState,
};

/// One checked decision.
pub(super) enum Checked<'a> {
    New(&'a ApprovalDecision, ApprovalId),
    Again(ApprovalId, Box<ApprovalOutcome>),
}

pub(super) fn refuse(text: impl Into<String>) -> ApprovalError {
    ApprovalError::Refused(text.into())
}

pub(super) fn pending(approval: &Approval) -> Result<ApprovalId, ApprovalError> {
    if approval.status == ApprovalStatus::Pending {
        Ok(approval.id)
    } else {
        Err(ApprovalError::NotPending(approval.status))
    }
}

pub(super) fn check_once<'a>(ids: impl Iterator<Item = &'a str>) -> Result<(), ApprovalError> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(refuse(format!("Approval batch repeats interrupt: {id}.")));
        }
    }
    Ok(())
}

pub(super) type Closed = (Vec<ApprovalId>, Vec<QuestionState>);

/// The open questions to close, and those that were closed before.
pub(super) fn check_cancelled(
    book: &Book,
    thread: &ApprovalThread,
    ids: &[String],
) -> Result<Closed, ApprovalError> {
    check_once(ids.iter().map(String::as_str))?;
    let (mut open, mut before) = Closed::default();
    for id in ids {
        if let Some(approval) = book.open(thread, id) {
            open.push(pending(approval)?);
            continue;
        }
        let approval = book.find(thread, id).ok_or(ApprovalError::Missing)?;
        if approval.status != ApprovalStatus::Cancelled {
            let text = "Approval cancellation conflicts with the retained terminal decision.";
            return Err(refuse(text));
        }
        before.push(approval.state());
    }
    Ok((open, before))
}

pub(super) fn check_all<'a>(
    book: &Book,
    thread: &ApprovalThread,
    decisions: &'a [ApprovalDecision],
) -> Result<Vec<Checked<'a>>, ApprovalError> {
    check_once(decisions.iter().map(|it| it.interrupt_id.as_str()))?;
    let check = |decision: &'a ApprovalDecision| {
        if let Some(approval) = book.open(thread, &decision.interrupt_id) {
            return check_new(approval, decision).map(|id| Checked::New(decision, id));
        }
        let approval = book
            .find(thread, &decision.interrupt_id)
            .ok_or(ApprovalError::Missing)?;
        let outcome = check_again(approval, decision)?;
        Ok(Checked::Again(approval.id, Box::new(outcome)))
    };
    decisions.iter().map(check).collect()
}

fn check_new(
    approval: &Approval,
    decision: &ApprovalDecision,
) -> Result<ApprovalId, ApprovalError> {
    let id = pending(approval)?;
    let is_other_tool = |name: &String| *name != approval.question.name;
    if decision.name.as_ref().is_some_and(is_other_tool) {
        return Err(refuse(
            "Approval decision tool name does not match the registered occurrence.",
        ));
    }
    let Some(arguments) = &decision.arguments else {
        return Err(refuse(
            "A pending approval decision must include canonical arguments.",
        ));
    };
    let shown = decision.original_arguments.as_ref().unwrap_or(arguments);
    if *shown != approval.question.arguments {
        return Err(refuse(
            "Approval decision arguments do not match the registered occurrence.",
        ));
    }
    Ok(id)
}

fn check_again(
    approval: &Approval,
    decision: &ApprovalDecision,
) -> Result<ApprovalOutcome, ApprovalError> {
    match approval.status {
        ApprovalStatus::Indeterminate => return Err(ApprovalError::Uncertain),
        ApprovalStatus::Expired => return Err(refuse("Approval authority has expired.")),
        _ => {}
    }
    let is_same = approval.decision.as_ref().is_some_and(|before| {
        let same = |now: &Option<String>, before: &Option<String>| now.is_none() || now == before;
        before.is_yes == decision.is_yes
            && same(&decision.name, &before.name)
            && same(&decision.arguments, &before.arguments)
            && same(&decision.original_arguments, &before.original_arguments)
    });
    if !is_same {
        return Err(refuse(
            "Approval decision conflicts with the retained terminal decision.",
        ));
    }
    approval.outcome.clone().ok_or_else(|| {
        let status = approval.status;
        refuse(format!(
            "Approval occurrence has no replayable terminal outcome: {status}."
        ))
    })
}
