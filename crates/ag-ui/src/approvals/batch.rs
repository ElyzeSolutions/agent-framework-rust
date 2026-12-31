//! Decisions of a person, and the steps of an approved call.

use std::collections::HashSet;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Content;

use super::book::Book;
use super::model::{
    Approval, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalOwner, ApprovalStatus,
    ApprovalThread, Decided, Decision, Permit, QuestionState,
};
use super::{ApprovalStore, rejection};

/// One checked decision.
enum Checked<'a> {
    New(&'a Decision, ApprovalId),
    Again(ApprovalId, Box<ApprovalOutcome>),
}

fn refuse(text: impl Into<String>) -> ApprovalError {
    ApprovalError::Refused(text.into())
}

impl ApprovalStore {
    /// Takes the decisions and the closed questions of one answer. All are right, or nothing changes.
    ///
    /// A yes gives a [`Permit`]. The same decision again gives the kept outcome.
    ///
    /// # Errors
    ///
    /// The reason why the answer does not fit.
    pub fn decide(
        &self,
        thread: &ApprovalThread,
        decisions: &[Decision],
        cancelled: &[String],
    ) -> Result<Decided, ApprovalError> {
        let mut book = self.open();
        let checked = check_cancelled(&book, thread, cancelled)
            .and_then(|closed| Ok((closed, check_all(&book, thread, decisions)?)));
        let ((closed, closed_before), checked) = checked.inspect_err(|error| {
            tracing::info!(
                approval_event = "authority_failure",
                error = %log_text(error),
                "the answer does not fit the open questions"
            );
        })?;
        let mut decided = Decided::default();
        for decision in checked {
            match decision {
                Checked::Again(id, outcome) => {
                    book.log("duplicate", id);
                    decided.questions.push(outcome.question.clone());
                    decided.kept.push(*outcome);
                }
                Checked::New(decision, id) => self.apply(&mut book, id, decision, &mut decided)?,
            }
        }
        decided.questions.extend(closed_before);
        for id in closed {
            decided
                .questions
                .push(self.close(&mut book, id, ApprovalStatus::Cancelled)?);
            book.log("cancellation", id);
        }
        Ok(decided)
    }

    fn apply(
        &self,
        book: &mut Book,
        id: ApprovalId,
        decision: &Decision,
        decided: &mut Decided,
    ) -> Result<(), ApprovalError> {
        let approval = book.get_mut(id)?;
        let owner = approval.question.owner;
        if decision.is_yes && owner == ApprovalOwner::Unavailable {
            // Nobody here can run it. The question stays open as it was, without this decision.
            return Ok(());
        }
        approval.decision = Some(decision.clone());
        if !decision.is_yes && owner != ApprovalOwner::Deferred {
            let result = rejection(&approval.question.call_id);
            let results = vec![result.clone()];
            let outcome = self.finish(book, id, ApprovalStatus::Rejected, results, vec![result])?;
            decided.questions.push(outcome.question);
            book.log("rejection", id);
            return Ok(());
        }
        if decision.is_yes
            && let Some(arguments) = &decision.arguments
        {
            approval.question.arguments.clone_from(arguments);
        }
        decided.permits.push(approval.permit());
        book.hold(id, ApprovalStatus::Claimed);
        book.log("claim", id);
        Ok(())
    }

    fn close(
        &self,
        book: &mut Book,
        id: ApprovalId,
        status: ApprovalStatus,
    ) -> Result<QuestionState, ApprovalError> {
        book.end(id, status, self.clock.now(), &self.limits);
        Ok(book.get(id)?.state())
    }

    fn finish(
        &self,
        book: &mut Book,
        id: ApprovalId,
        status: ApprovalStatus,
        results: Vec<Content>,
        contents: Vec<Content>,
    ) -> Result<ApprovalOutcome, ApprovalError> {
        let outcome = ApprovalOutcome {
            approval: id,
            results,
            contents,
            question: self.close(book, id, status)?,
        };
        book.get_mut(id)?.outcome = Some(outcome.clone());
        Ok(outcome)
    }

    /// Ends open questions without a decision. Nobody can answer them after that.
    ///
    /// # Errors
    ///
    /// A question is not open.
    pub fn expire(
        &self,
        thread: &ApprovalThread,
        ids: &[String],
    ) -> Result<Vec<QuestionState>, ApprovalError> {
        let mut book = self.open();
        let mut open = Vec::new();
        check_once(ids.iter().map(String::as_str))?;
        for id in ids {
            let approval = book.open(thread, id).ok_or(ApprovalError::Missing)?;
            open.push(pending(approval)?);
        }
        open.into_iter()
            .map(|id| {
                let state = self.close(&mut book, id, ApprovalStatus::Expired);
                book.log("expiration", id);
                state
            })
            .collect()
    }

    /// Says that the tool starts now. After this nobody knows if a second try is safe.
    ///
    /// # Errors
    ///
    /// Another owner must run the call, or the permission is not claimed any more.
    pub fn begin(&self, permit: &Permit, by: ApprovalOwner) -> Result<(), ApprovalError> {
        let mut book = self.open();
        let approval = book.get(permit.approval)?;
        let owner = approval.question.owner;
        if owner != by || permit.owner != by {
            return Err(ApprovalError::WrongOwner(owner));
        }
        if approval.status != ApprovalStatus::Claimed {
            return Err(ApprovalError::NotClaimed(approval.status));
        }
        book.hold(permit.approval, ApprovalStatus::Executing);
        book.log("execution_start", permit.approval);
        Ok(())
    }

    /// Keeps the result of the call. It must be exactly one, with the id of the call. The model service can also answer
    /// with the decision that it took.
    ///
    /// # Errors
    ///
    /// The tool did not start, or the contents have not exactly one result.
    pub fn settle(
        &self,
        permit: &Permit,
        contents: Vec<Content>,
    ) -> Result<ApprovalOutcome, ApprovalError> {
        let mut book = self.open();
        let approval = executing(&book, permit)?;
        let call_id = &approval.question.call_id;
        let mut results: Vec<Content> = contents
            .iter()
            .filter(|content| {
                let result = content.as_function_result();
                result.is_some_and(|result| result.call_id == *call_id)
            })
            .cloned()
            .collect();
        let answers = contents.iter().filter_map(|content| {
            let answer = content.as_approval_response()?;
            let call = answer.function_call.as_ref()?.as_function_call()?;
            (call.call_id == *call_id).then_some(answer.approved)
        });
        let answers: Vec<bool> = match permit.owner {
            ApprovalOwner::Local => Vec::new(),
            _ => answers.collect(),
        };
        if results.len() + answers.len() != 1 {
            return Err(refuse(
                "A settled approval must have exactly one result for its original call.",
            ));
        }
        let mut contents = contents;
        let mut status = ApprovalStatus::Settled;
        if answers.first() == Some(&false) {
            results = vec![rejection(call_id)];
            contents.clone_from(&results);
            status = ApprovalStatus::Rejected;
        }
        let outcome = self.finish(&mut book, permit.approval, status, results, contents)?;
        book.log("settlement", permit.approval);
        Ok(outcome)
    }

    /// The tool asked something before it had a result. The approval stays open.
    ///
    /// # Errors
    ///
    /// The tool did not start.
    pub fn pause(&self, permit: &Permit) -> Result<(), ApprovalError> {
        let mut book = self.open();
        executing(&book, permit)?;
        book.wait_again(permit.approval, self.clock.now(), true, &self.limits);
        Ok(())
    }

    /// The agent asks again about the same call, for example because the arguments changed. Only the new id counts, and a yes is for
    /// the arguments of the new question.
    ///
    /// # Errors
    ///
    /// The approval is not in use, or the id belongs to another question.
    pub fn ask_again(
        &self,
        permit: &Permit,
        request_id: &str,
        arguments: &str,
    ) -> Result<(), ApprovalError> {
        let mut book = self.open();
        let approval = book.get(permit.approval)?;
        if !matches!(
            approval.status,
            ApprovalStatus::Claimed | ApprovalStatus::Executing
        ) {
            return Err(ApprovalError::NotExecuting(approval.status));
        }
        if request_id.is_empty() {
            return Err(refuse("A replacement approval request id cannot be empty."));
        }
        let is_other = |thread| {
            let found = book.find(thread, request_id);
            found.is_some_and(|found| found.id != permit.approval)
        };
        if approval.question.threads.iter().any(is_other) {
            let text = "Replacement approval request id conflicts with another occurrence.";
            return Err(refuse(text));
        }
        book.unindex(permit.approval);
        let approval = book.get_mut(permit.approval)?;
        // The id of the call was the id of the question until now. It must stay what it is.
        approval.question.occurrence_id = Some(approval.occurrence_id().to_owned());
        approval.question.aliases = vec![request_id.to_owned()];
        approval.question.request_id = Some(request_id.to_owned());
        approval.question.asks_client = true;
        arguments.clone_into(&mut approval.question.arguments);
        request_id.clone_into(&mut approval.active_id);
        approval.decision = None;
        book.wait_again(permit.approval, self.clock.now(), true, &self.limits);
        book.index(permit.approval);
        book.log("generation_rotation", permit.approval);
        Ok(())
    }

    /// Gives a permission back. The tool did not start, so the person can decide again. With `fresh`, the question gets
    /// its full time again.
    ///
    /// # Errors
    ///
    /// The permission is not claimed.
    pub fn release(&self, permit: &Permit, fresh: bool) -> Result<(), ApprovalError> {
        let mut book = self.open();
        let approval = book.get(permit.approval)?;
        if approval.status != ApprovalStatus::Claimed {
            return Err(ApprovalError::NotClaimed(approval.status));
        }
        book.wait_again(permit.approval, self.clock.now(), fresh, &self.limits);
        Ok(())
    }

    /// The agent keeps a yes until the other questions of its batch have an answer. The client is not asked again.
    ///
    /// # Errors
    ///
    /// There is no yes that waits.
    pub fn retain(&self, permit: &Permit) -> Result<(), ApprovalError> {
        let mut book = self.open();
        let approval = book.get_mut(permit.approval)?;
        let is_yes = approval.decision.as_ref().is_some_and(|it| it.is_yes);
        if approval.status != ApprovalStatus::Claimed || !is_yes {
            let text = "Only an unstarted accepted claim can be retained as a collected decision.";
            return Err(refuse(text));
        }
        approval.question.asks_client = false;
        book.wait_again(permit.approval, self.clock.now(), false, &self.limits);
        Ok(())
    }

    /// Takes the kept yes decisions of a thread again, see [`retain`](Self::retain). Each run of the thread needs them: the agent
    /// can use them in any of its runs.
    ///
    /// # Errors
    ///
    /// One of them was not used in time. The session of the agent still has it, so the store forgets this session: the call must
    /// not run later.
    pub fn claim_retained(
        &self,
        thread: &ApprovalThread,
    ) -> Result<Vec<(Permit, Approval)>, ApprovalError> {
        let mut book = self.open();
        if book.is_outdated(thread) {
            book.remove_session(thread);
            return Err(refuse("Collected approval authority is no longer pending."));
        }
        let kept = book.of_thread(thread).filter(|it| it.is_kept());
        let kept: Vec<Approval> = kept.cloned().collect();
        for approval in &kept {
            book.hold(approval.id, ApprovalStatus::Claimed);
            book.log("claim", approval.id);
        }
        Ok(kept
            .into_iter()
            .map(|approval| (approval.permit(), approval))
            .collect())
    }

    /// Cleans up after a run that is gone. What did not start waits again. What can have started is uncertain, except
    /// when it has a retry key: then the same permission is good for another try, and the answer is yes.
    pub fn recover(&self, permit: &Permit) -> bool {
        let mut book = self.open();
        let Ok(approval) = book.get(permit.approval) else {
            // The store has forgotten it already.
            return false;
        };
        let now = self.clock.now();
        match approval.status {
            ApprovalStatus::Claimed => {
                book.wait_again(permit.approval, now, false, &self.limits);
            }
            ApprovalStatus::Executing => {
                let was_no = approval.decision.as_ref().is_some_and(|it| !it.is_yes);
                let has_key = approval.question.retry_key.is_some();
                if was_no {
                    book.wait_again(permit.approval, now, true, &self.limits);
                } else if has_key && approval.question.retry_key == permit.retry_key {
                    book.hold(permit.approval, ApprovalStatus::Claimed);
                    return true;
                } else {
                    book.end(
                        permit.approval,
                        ApprovalStatus::Indeterminate,
                        now,
                        &self.limits,
                    );
                    book.log("indeterminate_recovery", permit.approval);
                }
            }
            _ => {}
        }
        false
    }
}

fn pending(approval: &Approval) -> Result<ApprovalId, ApprovalError> {
    if approval.status == ApprovalStatus::Pending {
        Ok(approval.id)
    } else {
        Err(ApprovalError::NotPending(approval.status))
    }
}

fn executing<'a>(book: &'a Book, permit: &Permit) -> Result<&'a Approval, ApprovalError> {
    let approval = book.get(permit.approval)?;
    if approval.status == ApprovalStatus::Executing {
        Ok(approval)
    } else {
        Err(ApprovalError::NotExecuting(approval.status))
    }
}

fn check_once<'a>(ids: impl Iterator<Item = &'a str>) -> Result<(), ApprovalError> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(refuse(format!("Approval batch repeats interrupt: {id}.")));
        }
    }
    Ok(())
}

type Closed = (Vec<ApprovalId>, Vec<QuestionState>);

/// The open questions to close, and those that were closed before.
fn check_cancelled(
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

fn check_all<'a>(
    book: &Book,
    thread: &ApprovalThread,
    decisions: &'a [Decision],
) -> Result<Vec<Checked<'a>>, ApprovalError> {
    check_once(decisions.iter().map(|it| it.interrupt_id.as_str()))?;
    let check = |decision: &'a Decision| {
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

fn check_new(approval: &Approval, decision: &Decision) -> Result<ApprovalId, ApprovalError> {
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

fn check_again(approval: &Approval, decision: &Decision) -> Result<ApprovalOutcome, ApprovalError> {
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
