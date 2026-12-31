//! All approvals of a store, with their indexes. Its owner holds the lock.

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use agent_framework_core::types::JsonMap;

use super::Limits;
use super::model::{Approval, ApprovalError, ApprovalId, ApprovalStatus, ApprovalThread};

#[derive(Default)]
pub(super) struct Book {
    approvals: HashMap<ApprovalId, Entry>,
    threads: HashMap<ApprovalThread, Thread>,
    /// How many approvals each scope has.
    in_scope: HashMap<Option<String>, usize>,
    /// What ends next. A look at the first one is enough to know that nothing is due.
    due: BTreeSet<(Instant, ApprovalId)>,
    /// When the approvals in a session are forgotten, if nobody uses them.
    sessions_due: BTreeSet<(Instant, ApprovalThread)>,
    next: u64,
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
    /// The approvals in the session of the agent, and when they are forgotten.
    session: Option<(Instant, JsonMap)>,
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
        // A map with an owned key needs an owned key to look.
        let count = self.in_scope.get(&scope.map(str::to_owned));
        count.copied().unwrap_or(0)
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
        let scope = scope_of(&approval);
        *self.in_scope.entry(scope).or_default() += 1;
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
        entry.approval.status = ApprovalStatus::Pending;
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
        let scope = scope_of(&entry.approval);
        if let Some(count) = self.in_scope.get_mut(&scope) {
            *count -= 1;
            if *count == 0 {
                self.in_scope.remove(&scope);
            }
        }
    }

    pub(super) fn session(&self, thread: &ApprovalThread) -> Option<&JsonMap> {
        let session = self.threads.get(thread)?.session.as_ref();
        session.map(|(_, state)| state)
    }

    pub(super) fn set_session(&mut self, thread: &ApprovalThread, state: JsonMap, until: Instant) {
        self.remove_session(thread);
        self.sessions_due.insert((until, thread.clone()));
        let known = self.threads.entry(thread.clone()).or_default();
        known.session = Some((until, state));
    }

    pub(super) fn remove_session(&mut self, thread: &ApprovalThread) {
        let Some(known) = self.threads.get_mut(thread) else {
            return;
        };
        if let Some((due, _)) = known.session.take() {
            self.sessions_due.remove(&(due, thread.clone()));
        }
        if known.is_empty() {
            self.threads.remove(thread);
        }
    }

    pub(super) fn sessions(&self) -> usize {
        self.sessions_due.len()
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

fn scope_of(approval: &Approval) -> Option<String> {
    let thread = approval.question.threads.first()?;
    thread.scope().map(str::to_owned)
}
