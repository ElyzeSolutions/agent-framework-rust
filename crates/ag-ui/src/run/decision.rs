//! The answers of a person to approvals, compared with what the server knows.
//!
//! The client says only which question it means, and yes or no. All others come from the store.

use std::collections::BTreeSet;

use agent_framework_core::types::{Content, JsonMap};
use serde_json::Value;

use super::payload::{self, Editing, INVALID, Said};
use crate::approvals::{
    Approval, ApprovalDecision, ApprovalError, ApprovalOwner, ApprovalStatus, ApprovalStore,
    ApprovalThread, Decided, Permit,
};
use crate::resume::{
    ResumeAnswer, ResumeCodes, ResumeProblem, StrictAnswer, check_answers, read_answers,
};

const NOT_FOUND: &str = "APPROVAL_RESUME_NOT_FOUND";
const CODES: ResumeCodes = ResumeCodes {
    required: "APPROVAL_RESUME_REQUIRED",
    invalid: INVALID,
    unknown: NOT_FOUND,
    missing: "APPROVAL_RESUME_MISSING_INTERRUPT",
};

/// One decision that goes to the agent.
#[derive(Debug)]
pub(super) struct Verdict {
    /// The question, as it was before the decision.
    pub(super) approval: Approval,
    pub(super) is_yes: bool,
    /// The arguments to run with.
    pub(super) arguments: JsonMap,
}

/// What the answers gave.
#[derive(Debug, Default)]
pub(super) struct Answered {
    /// The permissions of this run.
    pub(super) permits: Vec<Permit>,
    /// The decisions for the agent.
    pub(super) verdicts: Vec<Verdict>,
    /// Results of calls that an earlier try of the same request ran.
    pub(super) results: Vec<Content>,
    /// The questions that need nothing else.
    pub(super) handled: BTreeSet<String>,
    /// The questions that the person closed.
    pub(super) cancelled: BTreeSet<String>,
    /// The questions that must go away from the snapshot.
    pub(super) over: BTreeSet<String>,
}

impl Answered {
    /// Did the person only close questions?
    pub(super) fn is_only_cancelled(&self) -> bool {
        !self.cancelled.is_empty() && self.cancelled == self.handled
    }

    fn take(&mut self, decided: Decided) {
        for outcome in decided.kept {
            if outcome.question.status == Some(ApprovalStatus::Settled) {
                self.results.extend(outcome.results);
            }
        }
        let over = decided
            .questions
            .into_iter()
            .filter(crate::QuestionState::is_over);
        self.over.extend(over.map(|question| question.interrupt_id));
        self.permits.extend(decided.permits);
    }
}

/// The place where the approvals of a run are.
pub(super) struct Desk<'a> {
    pub(super) store: &'a ApprovalStore,
    pub(super) thread: &'a ApprovalThread,
    /// The agent keeps its questions itself, as a workflow does.
    pub(super) keeps_questions: bool,
}

impl Desk<'_> {
    /// Checks the answers and takes them. All are right, or nothing changes.
    ///
    /// `expected` are the approvals that the stored conversation waits for.
    pub(super) fn answer(
        &self,
        answers: Option<&Value>,
        expected: &BTreeSet<String>,
    ) -> Result<Answered, ResumeProblem> {
        let read: Vec<_> = answers.map(read_answers).into_iter().flatten().collect();
        let waiting: BTreeSet<String> = self.store.waiting(self.thread, true).into_iter().collect();
        let known = self.finished(&read, &waiting, expected);
        let open: BTreeSet<String> = expected
            .iter()
            .chain(&waiting)
            .cloned()
            .chain(known)
            .collect();
        if open.is_empty() {
            return self.repeat(&read);
        }
        let read = check_answers(answers, &open, CODES)?;
        self.take(&read, &waiting, expected)
    }

    /// The questions that have an end already. The same answer again gives the same outcome.
    fn finished(
        &self,
        answers: &[ResumeAnswer],
        waiting: &BTreeSet<String>,
        expected: &BTreeSet<String>,
    ) -> Vec<String> {
        // The model service can use an id again. Then the new question counts.
        let asked: BTreeSet<String> = waiting
            .iter()
            .filter_map(|id| self.store.find_open(self.thread, id))
            .map(|approval| approval.occurrence_id().to_owned())
            .collect();
        let has_others = !waiting.is_empty() || !expected.is_empty();
        let is_finished = |approval: &Approval, id: &str| {
            let has_answer = matches!(
                approval.status,
                ApprovalStatus::Settled | ApprovalStatus::Rejected | ApprovalStatus::Cancelled
            );
            approval.status.is_over()
                && (has_others || has_answer)
                && approval.active_id == id
                && !asked.contains(approval.occurrence_id())
        };
        answers
            .iter()
            .filter(|answer| {
                let approval = self.store.find(self.thread, &answer.id);
                approval.is_some_and(|approval| is_finished(&approval, &answer.id))
            })
            .map(|answer| answer.id.clone())
            .collect()
    }

    /// No approval waits. An answer to one that ended says why it is late. An answer to something else is not for this part.
    fn repeat(&self, answers: &[ResumeAnswer]) -> Result<Answered, ResumeProblem> {
        let Some(first) = answers.first() else {
            return Ok(Answered::default());
        };
        let is_decision = |answer: &ResumeAnswer| {
            let decides = |value: &Value| value.get("accepted").or(value.get("approved")).is_some();
            answer.status.as_deref() == Some("cancelled") || decides(&answer.value)
        };
        if !answers.iter().any(is_decision) {
            return Ok(Answered::default());
        }
        let known = answers
            .iter()
            .all(|answer| self.store.find(self.thread, &answer.id).is_some());
        if !known {
            return Err(not_found(&first.id));
        }
        let strict = answers.iter().map(|answer| StrictAnswer {
            interrupt_id: answer.id.clone(),
            status: answer
                .status
                .clone()
                .unwrap_or_else(|| "resolved".to_owned()),
            payload: answer.value.clone(),
        });
        self.take(
            &strict.collect::<Vec<_>>(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
    }

    fn editing(&self, approval: &Approval) -> Editing {
        let question = &approval.question;
        let id = question.occurrence_id.as_deref();
        if question.server_label.is_some() {
            Editing::Hosted
        } else if self.keeps_questions && id.is_some_and(|id| !id.is_empty()) {
            Editing::Recorded
        } else {
            Editing::Person
        }
    }

    fn take(
        &self,
        answers: &[StrictAnswer],
        waiting: &BTreeSet<String>,
        expected: &BTreeSet<String>,
    ) -> Result<Answered, ResumeProblem> {
        let mut answered = Answered::default();
        let mut decisions = Vec::new();
        let mut closed = Vec::new();
        for answer in answers {
            let id = &answer.interrupt_id;
            let is_cancelled = answer.status == "cancelled";
            let Some(approval) = self.store.find(self.thread, id) else {
                if is_cancelled && expected.contains(id) {
                    // The server has restarted. Nothing can run, so the question can go.
                    answered.handled.insert(id.clone());
                    answered.cancelled.insert(id.clone());
                    continue;
                }
                if !waiting.is_empty() || expected.contains(id) {
                    return Err(not_found(id));
                }
                continue;
            };
            answered.handled.insert(id.clone());
            if is_cancelled {
                answered.cancelled.insert(id.clone());
                closed.push(id.clone());
                continue;
            }
            let shown = shown_arguments(&approval);
            let asked = payload::Asked {
                id,
                arguments: &shown,
                forced: &approval.question.forced_arguments,
                editing: self.editing(&approval),
            };
            let said = payload::read(&answer.payload, &asked)?;
            decisions.push(ApprovalDecision {
                interrupt_id: id.clone(),
                is_yes: said.is_yes,
                arguments: Some(said.canonical()),
                name: Some(approval.question.name.clone()),
                original_arguments: Some(shown),
            });
            let Said { is_yes, arguments } = said;
            answered.verdicts.push(Verdict {
                approval,
                is_yes,
                arguments,
            });
        }
        let decided = self.store.decide(self.thread, &decisions, &closed);
        let decided = decided.map_err(|error: ApprovalError| ResumeProblem {
            message: error.to_string(),
            code: INVALID,
        })?;
        let kept: BTreeSet<_> = decided
            .kept
            .iter()
            .map(|outcome| outcome.approval)
            .collect();
        let permitted: BTreeSet<_> = decided
            .permits
            .iter()
            .map(|permit| permit.approval)
            .collect();
        answered.verdicts.retain(|verdict| {
            let id = verdict.approval.id;
            let is_no =
                !verdict.is_yes && verdict.approval.question.owner != ApprovalOwner::Unavailable;
            let goes_on = !kept.contains(&id) && (permitted.contains(&id) || is_no);
            if !goes_on && verdict.is_yes && !kept.contains(&id) {
                tracing::warn!("an approval remains pending: nobody here can run the call");
            }
            goes_on
        });
        answered.take(decided);
        Ok(answered)
    }
}

/// The arguments of the question. A later answer must be compared with them, not with the ones that the person made.
fn shown_arguments(approval: &Approval) -> String {
    let decision = approval
        .decision
        .as_ref()
        .filter(|_| approval.status.is_over());
    let shown = decision.and_then(|decision| decision.original_arguments.clone());
    shown.unwrap_or_else(|| approval.question.arguments.clone())
}

fn not_found(id: &str) -> ResumeProblem {
    ResumeProblem {
        message: format!("No pending approval interrupt found for resume interruptId '{id}'."),
        code: NOT_FOUND,
    }
}
