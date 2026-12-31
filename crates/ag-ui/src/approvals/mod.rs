//! What the server knows about questions to a person.
//!
//! A client sends only an id and a decision. The name of the tool, its arguments, the thread and the owner come from
//! here. Each approval has exactly one state, and each step is one short, locked change:
//!
//! `pending -> claimed -> executing -> settled`, and `rejected`, `cancelled`, `expired`, `indeterminate`.

mod batch;
mod book;
mod kept;
mod model;

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Clock, SystemClock};

use book::Book;
pub(crate) use kept::has_answer;
pub use model::{
    Approval, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalOwner, ApprovalStatus,
    ApprovalThread, Decided, Decision, NewApproval, Permit, QuestionState,
};

/// The text for the model when a person said no.
const REJECTED: &str = "Error: Tool call invocation was rejected by user.";

/// Keeps the approvals of this process.
///
/// A restart loses them, and another machine does not know them. An open question then has no answer: the client gets
/// a clear error, and the tool does not run.
///
/// Nothing that waits is thrown away to make room. A full store refuses new questions.
pub struct ApprovalStore {
    limits: Limits,
    clock: Arc<dyn Clock>,
    book: Mutex<Book>,
}

/// How long and how many.
#[derive(Debug, Clone, Copy)]
struct Limits {
    max: usize,
    pending: Duration,
    uncertain: Duration,
    over: Duration,
}

impl Default for ApprovalStore {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for ApprovalStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApprovalStore")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// Uses a time or a number that must not be 0.
fn above_zero(name: &str, is_zero: bool) -> Result<()> {
    if is_zero {
        let text = format!("{name} must be greater than 0.");
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(())
}

impl ApprovalStore {
    /// A store for 10,000 approvals in each scope. An open question lives for 24 hours, an uncertain one for 7 days, and
    /// a finished one for 15 minutes.
    #[must_use]
    pub fn new() -> Self {
        const MINUTE: u64 = 60;
        const DAY: u64 = 24 * 60 * MINUTE;
        Self {
            limits: Limits {
                max: 10_000,
                pending: Duration::from_secs(DAY),
                uncertain: Duration::from_secs(7 * DAY),
                over: Duration::from_secs(15 * MINUTE),
            },
            clock: Arc::new(SystemClock),
            book: Mutex::default(),
        }
    }

    /// How many approvals each scope can have, and how many sessions with approvals.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn max_entries(mut self, max: usize) -> Result<Self> {
        above_zero("max_entries", max == 0)?;
        self.limits.max = max;
        Ok(self)
    }

    /// How long a question waits for a person.
    ///
    /// # Errors
    ///
    /// The time is 0.
    pub fn pending_for(mut self, time: Duration) -> Result<Self> {
        above_zero("pending_retention", time.is_zero())?;
        self.limits.pending = time;
        Ok(self)
    }

    /// How long the store knows that a tool can have run. The approvals of a session that nobody uses are kept for this
    /// time too.
    ///
    /// # Errors
    ///
    /// The time is 0.
    pub fn uncertain_for(mut self, time: Duration) -> Result<Self> {
        above_zero("indeterminate_retention", time.is_zero())?;
        self.limits.uncertain = time;
        Ok(self)
    }

    /// How long the same decision again gives the same result.
    ///
    /// # Errors
    ///
    /// The time is 0.
    pub fn finished_for(mut self, time: Duration) -> Result<Self> {
        above_zero("terminal_retention", time.is_zero())?;
        self.limits.over = time;
        Ok(self)
    }

    /// Another clock, for a test.
    #[must_use]
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The book without entries that are due.
    fn open(&self) -> MutexGuard<'_, Book> {
        let mut book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
        book.tidy(self.clock.now(), &self.limits);
        book
    }

    /// Asks a question. The same question again gives the approval that is there.
    ///
    /// # Errors
    ///
    /// The store is full, another run uses the approval, or an id belongs to another open question.
    pub fn ask(&self, mut question: NewApproval) -> Result<Approval, ApprovalError> {
        let refuse = |text: &str| Err(ApprovalError::Refused(text.to_owned()));
        question.aliases.insert(0, question.interrupt_id.clone());
        keep_first(&mut question.aliases);
        keep_first(&mut question.threads);
        let Some(first) = question.threads.first() else {
            return refuse("An approval occurrence requires at least one scoped thread identity.");
        };
        if question
            .threads
            .iter()
            .any(|it| it.scope() != first.scope())
        {
            return refuse("All threads of an approval occurrence must have the same scope.");
        }
        let mut book = self.open();
        let mut known: Option<ApprovalId> = None;
        for thread in &question.threads {
            for alias in &question.aliases {
                let Some(found) = book.open(thread, alias) else {
                    continue;
                };
                if known.is_some_and(|id| id != found.id) {
                    return refuse("Approval aliases resolve to different pending occurrences.");
                }
                known = Some(found.id);
            }
        }
        if let Some(id) = known {
            return Self::ask_known(&mut book, id, question);
        }
        if book.count(first.scope()) >= self.limits.max {
            // Safe in a log: `Full` has a fixed text.
            tracing::warn!(
                approval_event = "capacity_failure",
                "{}",
                ApprovalError::Full
            );
            return Err(ApprovalError::Full);
        }
        let make = |id| Approval {
            id,
            active_id: question.interrupt_id.clone(),
            question,
            status: ApprovalStatus::Pending,
            decision: None,
            outcome: None,
        };
        let id = book.add(make, self.clock.now(), &self.limits);
        book.log("registration", id);
        book.get(id).cloned()
    }

    /// The same question under more ids.
    fn ask_known(
        book: &mut Book,
        id: ApprovalId,
        question: NewApproval,
    ) -> Result<Approval, ApprovalError> {
        let known = book.get_mut(id)?;
        if known.status != ApprovalStatus::Pending {
            return Err(ApprovalError::NotPending(known.status));
        }
        let mut same = question.clone();
        same.interrupt_id.clone_from(&known.question.interrupt_id);
        same.occurrence_id = Some(question.occurrence_id.unwrap_or(question.interrupt_id));
        let mut before = known.question.clone();
        before.occurrence_id = Some(known.occurrence_id().to_owned());
        same.threads.clone_from(&before.threads);
        same.aliases.clone_from(&before.aliases);
        if same != before {
            let text = "Approval alias conflicts with an existing pending occurrence.";
            return Err(ApprovalError::Refused(text.to_owned()));
        }
        known.question.threads.extend(question.threads);
        known.question.aliases.extend(question.aliases);
        keep_first(&mut known.question.threads);
        keep_first(&mut known.question.aliases);
        book.index(id);
        book.get(id).cloned()
    }

    /// What the store knows about an approval.
    #[must_use]
    pub fn get(&self, id: ApprovalId) -> Option<Approval> {
        self.open().get(id).ok().cloned()
    }

    /// Keeps the result of a call beside an approved one. The model asked for both together, so the same yes shows both again.
    /// Nothing happens when the approved call has no result.
    pub fn add_result(&self, id: ApprovalId, result: Content) {
        let mut book = self.open();
        let approval = book.get_mut(id).ok();
        let approval = approval.filter(|it| it.status == ApprovalStatus::Settled);
        if let Some(outcome) = approval.and_then(|it| it.outcome.as_mut()) {
            outcome.results.push(result);
        }
    }

    /// The question with this id in a thread. An open one wins over one that is over.
    #[must_use]
    pub fn find(&self, thread: &ApprovalThread, id: &str) -> Option<Approval> {
        self.open().find(thread, id).cloned()
    }

    /// The question with this id, when it has no end yet.
    #[must_use]
    pub fn find_open(&self, thread: &ApprovalThread, id: &str) -> Option<Approval> {
        self.open().open(thread, id).cloned()
    }

    /// All approvals of a thread, the oldest first.
    #[must_use]
    pub fn of_thread(&self, thread: &ApprovalThread) -> Vec<Approval> {
        self.open().of_thread(thread).cloned().collect()
    }

    /// The ids of the questions that wait. With `for_client` only those that the client must answer.
    #[must_use]
    pub fn waiting(&self, thread: &ApprovalThread, for_client: bool) -> Vec<String> {
        let book = self.open();
        let waiting = book.of_thread(thread).filter(|approval| {
            approval.status == ApprovalStatus::Pending
                && (approval.question.asks_client || !for_client)
        });
        waiting.map(|approval| approval.active_id.clone()).collect()
    }

    /// What the store knows about these questions of a stored conversation.
    #[must_use]
    pub fn compare(&self, thread: &ApprovalThread, ids: &[String]) -> Vec<QuestionState> {
        let book = self.open();
        ids.iter()
            .map(|id| match book.find(thread, id) {
                Some(approval) => approval.state(),
                None => QuestionState {
                    interrupt_id: id.clone(),
                    approval: None,
                    status: None,
                },
            })
            .collect()
    }

    /// Keeps the approvals of the session of the agent for the next run. They never go to a client.
    ///
    /// # Errors
    ///
    /// The scope has too many sessions already.
    pub fn save_session(
        &self,
        thread: &ApprovalThread,
        state: JsonMap,
    ) -> Result<(), ApprovalError> {
        let mut book = self.open();
        if book.session(thread).is_none() && book.sessions(thread.scope()) >= self.limits.max {
            return Err(ApprovalError::Full);
        }
        let now = self.clock.now();
        let until = now.checked_add(self.limits.uncertain).unwrap_or(now);
        book.set_session(thread, state, until);
        Ok(())
    }

    /// The approvals of the session of the agent.
    #[must_use]
    pub fn session(&self, thread: &ApprovalThread) -> Option<JsonMap> {
        self.open().session(thread).cloned()
    }

    /// Forgets the approvals of the session of the agent.
    pub fn remove_session(&self, thread: &ApprovalThread) {
        self.open().remove_session(thread);
    }
}

/// The result of a call that a person refused.
fn rejection(call_id: &str) -> Content {
    Content::function_result(call_id, REJECTED)
}

/// Removes places that came before.
fn keep_first<T: PartialEq>(list: &mut Vec<T>) {
    let mut kept: Vec<T> = Vec::with_capacity(list.len());
    for item in list.drain(..) {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    *list = kept;
}
