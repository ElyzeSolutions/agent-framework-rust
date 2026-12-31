//! All approvals of a store, with their indexes. Its owner holds the lock.

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use agent_framework_core::types::JsonMap;

use super::Limits;
use super::kept::has_answer;
use super::model::{Approval, ApprovalError, ApprovalId, ApprovalStatus, ApprovalThread};

#[derive(Default)]
pub(super) struct Book {
    approvals: HashMap<ApprovalId, Entry>,
    threads: HashMap<ApprovalThread, Thread>,
    /// How many approvals each scope has.
    in_scope: Counts,
    /// How many sessions with approvals each scope has.
    sessions_in_scope: Counts,
    /// What ends next. A look at the first one is enough to know that nothing is due.
    due: BTreeSet<(Instant, ApprovalId)>,
    /// When the approvals in a session are forgotten, if nobody uses them.
    sessions_due: BTreeSet<(Instant, ApprovalThread)>,
    next: u64,
}

/// A number for each scope. A scope without anything is not in it.
#[derive(Default)]
struct Counts(HashMap<Option<String>, usize>);

impl Counts {
    fn of(&self, scope: Option<&str>) -> usize {
        // A map with an owned key needs an owned key to look.
        let count = self.0.get(&scope.map(str::to_owned));
        count.copied().unwrap_or(0)
    }

    fn add(&mut self, scope: Option<&str>) {
        *self.0.entry(scope.map(str::to_owned)).or_default() += 1;
    }

    fn remove(&mut self, scope: Option<&str>) {
        let scope = scope.map(str::to_owned);
        if let Some(count) = self.0.get_mut(&scope) {
            *count -= 1;
            if *count == 0 {
                self.0.remove(&scope);
            }
        }
    }
}

struct Entry {
    approval: Approval,
    /// Since when the question waits.
    since: Instant,
    /// When the state ends by itself.
    due: Option<Instant>,
}

/// What one thread has.
#[derive(Default)]
struct Thread {
    approvals: BTreeSet<ApprovalId>,
    /// Open questions by each of their ids. A newer question can have the id of an old one.
    open: HashMap<String, ApprovalId>,
    over: HashMap<String, ApprovalId>,
    /// The approvals in the session of the agent, and when they are forgotten. A time that no clock can show never comes.
    session: Option<(Option<Instant>, JsonMap)>,
    /// The calls with a kept yes that nobody used in time. The agent can still have the yes in its session.
    outdated: BTreeSet<String>,
}

impl Thread {
    fn is_empty(&self) -> bool {
        self.approvals.is_empty() && self.session.is_none()
    }
}

impl Book {
    /// Ends what is due: open questions expire, and old ends are forgotten.
    pub(super) fn tidy(&mut self, now: Instant, limits: &Limits) {
        while let Some((at, id)) = self.due.first().copied()
            && at <= now
        {
            let Some(entry) = self.approvals.get(&id) else {
                self.due.pop_first();
                continue;
            };
            if entry.approval.status == ApprovalStatus::Pending {
                self.outdate(id);
                self.end(id, ApprovalStatus::Expired, at, limits);
                self.log("expiration", id);
            } else {
                self.log("retention_purge", id);
                self.forget(id);
            }
        }
        while self.sessions_due.first().is_some_and(|(at, _)| *at <= now) {
            if let Some((_, thread)) = self.sessions_due.pop_first() {
                self.remove_session(&thread);
            }
        }
    }

    /// Remembers a kept yes that is not good any more.
    fn outdate(&mut self, id: ApprovalId) {
        let Some(entry) = self.approvals.get(&id).filter(|it| it.approval.is_kept()) else {
            return;
        };
        for key in &entry.approval.question.threads {
            if let Some(thread) = self.threads.get_mut(key) {
                let call = entry.approval.occurrence_id().to_owned();
                thread.outdated.insert(call);
            }
        }
    }

    /// Does the session of the agent have a yes that is not good any more?
    pub(super) fn is_outdated(&self, thread: &ApprovalThread) -> bool {
        let Some(thread) = self.threads.get(thread) else {
            return false;
        };
        let session = thread.session.as_ref();
        session.is_some_and(|(_, state)| thread.outdated.iter().any(|call| has_answer(state, call)))
    }

    pub(super) fn get(&self, id: ApprovalId) -> Result<&Approval, ApprovalError> {
        let entry = self.approvals.get(&id).ok_or(ApprovalError::Missing)?;
        Ok(&entry.approval)
    }

    pub(super) fn get_mut(&mut self, id: ApprovalId) -> Result<&mut Approval, ApprovalError> {
        let entry = self.approvals.get_mut(&id).ok_or(ApprovalError::Missing)?;
        Ok(&mut entry.approval)
    }

    /// The open question with this id.
    pub(super) fn open(&self, thread: &ApprovalThread, id: &str) -> Option<&Approval> {
        let id = self.threads.get(thread)?.open.get(id)?;
        self.get(*id).ok()
    }

    /// The question with this id. An open one wins over one that is over.
    pub(super) fn find(&self, thread: &ApprovalThread, id: &str) -> Option<&Approval> {
        let known = self.threads.get(thread)?;
        let id = known.open.get(id).or_else(|| known.over.get(id))?;
        self.get(*id).ok()
    }

    /// The questions of a thread, the oldest first.
    pub(super) fn of_thread(&self, thread: &ApprovalThread) -> impl Iterator<Item = &Approval> {
        let ids = self.threads.get(thread).map(|thread| &thread.approvals);
        ids.into_iter()
            .flatten()
            .filter_map(|id| self.get(*id).ok())
    }

    pub(super) fn count(&self, scope: Option<&str>) -> usize {
        self.in_scope.of(scope)
    }

    pub(super) fn add(
        &mut self,
        make: impl FnOnce(ApprovalId) -> Approval,
        now: Instant,
        limits: &Limits,
    ) -> ApprovalId {
        let id = ApprovalId(self.next);
        self.next += 1;
        let approval = make(id);
        self.in_scope.add(scope_of(&approval));
        self.approvals.insert(
            id,
            Entry {
                approval,
                since: now,
                due: None,
            },
        );
        self.wait_until(id, now.checked_add(limits.pending));
        self.index(id);
        id
    }

    /// Writes the ids of an open question into the index of its threads.
    pub(super) fn index(&mut self, id: ApprovalId) {
        let Some(entry) = self.approvals.get(&id) else {
            return;
        };
        let question = &entry.approval.question;
        for thread in &question.threads {
            let thread = self.threads.entry(thread.clone()).or_default();
            thread.approvals.insert(id);
            for alias in &question.aliases {
                thread.open.insert(alias.clone(), id);
            }
        }
    }

    /// Takes the ids of an open question out of the index.
    pub(super) fn unindex(&mut self, id: ApprovalId) {
        self.move_index(id, false);
    }

    fn move_index(&mut self, id: ApprovalId, to_over: bool) {
        let Some(entry) = self.approvals.get(&id) else {
            return;
        };
        let question = &entry.approval.question;
        for thread in &question.threads {
            let Some(thread) = self.threads.get_mut(thread) else {
                continue;
            };
            for alias in &question.aliases {
                if thread.open.get(alias) == Some(&id) {
                    thread.open.remove(alias);
                }
                if to_over {
                    thread.over.insert(alias.clone(), id);
                }
            }
        }
    }

    /// The question waits for a person again. With `fresh`, its time starts from the beginning.
    ///
    /// The screen shows the first arguments. So an open question has them again, and the last decision with its changes is gone.
    /// Only a yes that the agent keeps stays as it is: nobody is asked again.
    pub(super) fn wait_again(
        &mut self,
        id: ApprovalId,
        now: Instant,
        fresh: bool,
        limits: &Limits,
    ) {
        let Some(entry) = self.approvals.get_mut(&id) else {
            return;
        };
        let approval = &mut entry.approval;
        approval.status = ApprovalStatus::Pending;
        if approval.question.asks_client
            && let Some(before) = approval.decision.take()
            && let Some(shown) = before.original_arguments
        {
            approval.question.arguments = shown;
        }
        if fresh {
            entry.since = now;
        }
        let until = entry.since.checked_add(limits.pending);
        self.wait_until(id, until);
    }

    /// The question is in use: no time ends it.
    pub(super) fn hold(&mut self, id: ApprovalId, status: ApprovalStatus) {
        if let Some(entry) = self.approvals.get_mut(&id) {
            entry.approval.status = status;
        }
        self.wait_until(id, None);
    }

    /// The end of a question.
    pub(super) fn end(
        &mut self,
        id: ApprovalId,
        status: ApprovalStatus,
        at: Instant,
        limits: &Limits,
    ) {
        if let Some(entry) = self.approvals.get_mut(&id) {
            entry.approval.status = status;
        }
        self.move_index(id, true);
        let kept = if status.can_be_forgotten() {
            limits.over
        } else {
            limits.uncertain
        };
        self.wait_until(id, at.checked_add(kept));
    }

    fn wait_until(&mut self, id: ApprovalId, due: Option<Instant>) {
        let Some(entry) = self.approvals.get_mut(&id) else {
            return;
        };
        if let Some(old) = std::mem::replace(&mut entry.due, due) {
            self.due.remove(&(old, id));
        }
        self.due.extend(due.map(|due| (due, id)));
    }

    fn forget(&mut self, id: ApprovalId) {
        self.wait_until(id, None);
        let Some(entry) = self.approvals.remove(&id) else {
            return;
        };
        let question = &entry.approval.question;
        for key in &question.threads {
            let Some(thread) = self.threads.get_mut(key) else {
                continue;
            };
            thread.approvals.remove(&id);
            for alias in &question.aliases {
                if thread.over.get(alias) == Some(&id) {
                    thread.over.remove(alias);
                }
            }
            if thread.is_empty() {
                self.threads.remove(key);
            }
        }
        self.in_scope.remove(scope_of(&entry.approval));
    }

    pub(super) fn session(&self, thread: &ApprovalThread) -> Option<&JsonMap> {
        let session = self.threads.get(thread)?.session.as_ref();
        session.map(|(_, state)| state)
    }

    pub(super) fn set_session(
        &mut self,
        thread: &ApprovalThread,
        state: JsonMap,
        until: Option<Instant>,
    ) {
        let known = self.threads.get_mut(thread);
        let mut outdated = known.map_or_else(BTreeSet::new, |it| std::mem::take(&mut it.outdated));
        outdated.retain(|call| has_answer(&state, call));
        self.remove_session(thread);
        let due = until.map(|until| (until, thread.clone()));
        self.sessions_due.extend(due);
        self.sessions_in_scope.add(thread.scope());
        let known = self.threads.entry(thread.clone()).or_default();
        known.session = Some((until, state));
        known.outdated = outdated;
    }

    pub(super) fn remove_session(&mut self, thread: &ApprovalThread) {
        let Some(known) = self.threads.get_mut(thread) else {
            return;
        };
        known.outdated.clear();
        if let Some((due, _)) = known.session.take() {
            if let Some(due) = due {
                self.sessions_due.remove(&(due, thread.clone()));
            }
            self.sessions_in_scope.remove(thread.scope());
        }
        if known.is_empty() {
            self.threads.remove(thread);
        }
    }

    pub(super) fn sessions(&self, scope: Option<&str>) -> usize {
        self.sessions_in_scope.of(scope)
    }

    /// One line for each step. It has no name of a tool, no arguments and no id of a client.
    pub(super) fn log(&self, event: &'static str, id: ApprovalId) {
        let Ok(approval) = self.get(id) else {
            return;
        };
        // Safe in a log: `event` and `owner` are words of this crate.
        tracing::info!(
            approval_event = event,
            approval_id = id.0,
            approval_status = approval.status.name(),
            approval_owner = %approval.question.owner,
            "AG-UI approval lifecycle transition"
        );
    }
}

fn scope_of(approval: &Approval) -> Option<&str> {
    approval.question.threads.first()?.scope()
}
