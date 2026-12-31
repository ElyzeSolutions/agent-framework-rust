//! Ends a tree of processes on Linux and macOS.

use std::collections::BTreeSet;
use std::future::{Future, pending};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::process::{Signal, kill_process, kill_process_group};
use tokio::time::{sleep, timeout};

use super::Process;
use super::table::{Entry, Table, pid};

/// A group has no handle to wait for, so it is asked again after this time.
const POLL: Duration = Duration::from_millis(50);
/// A stopped process starts nothing new. So a few rounds find everything, also when a program starts others all the time.
const ROUNDS: usize = 8;

/// The first process, which is also the name of the group, and everything that was found below it.
#[derive(Debug)]
pub(super) struct Tree {
    first: u32,
    found: Mutex<BTreeSet<Entry>>,
}

impl Tree {
    pub(super) fn new(first: u32) -> Self {
        Self {
            first,
            found: Mutex::default(),
        }
    }

    pub(super) fn id(&self) -> u32 {
        self.first
    }

    /// A signal reaches the first process directly, so its waiter has nothing to do.
    #[expect(clippy::unused_self, reason = "Windows needs it")]
    pub(super) fn end_of_first(&self) -> impl Future<Output = ()> + Send + 'static {
        pending()
    }

    pub(super) fn interrupt(&self) {
        if let Some(group) = pid(self.first) {
            // It ended since the caller looked.
            let _ = kill_process_group(group, Signal::INT);
        }
    }

    pub(super) async fn kill(&self, process: &Process, grace: Duration) {
        let all = self.search(&Table::read(), process.exit_code().is_none());
        signal(&all, Signal::TERM);
        // A program that stands still cannot react.
        signal(&all, Signal::CONT);

        let gone = async {
            process.wait().await;
            while !self.search(&Table::read(), false).is_empty() {
                sleep(POLL).await;
            }
        };
        if timeout(grace, gone).await.is_err() {
            self.kill_now(process.exit_code().is_none());
            // The end by force needs a moment too. Without an answer there is nothing more to do.
            let _ = timeout(grace, process.wait()).await;
        }
    }

    /// Stops everything first, so that nothing new can start, and then ends it.
    pub(super) fn kill_now(&self, first_lives: bool) {
        let mut stopped = BTreeSet::new();
        for _ in 0..ROUNDS {
            let mut new = self.search(&Table::read(), first_lives);
            new.retain(|entry| !stopped.contains(entry));
            if new.is_empty() {
                break;
            }
            signal(&new, Signal::STOP);
            stopped.extend(new);
        }
        signal(&stopped, Signal::KILL);
    }

    /// Looks for the processes of the tree that live now, and remembers them.
    fn search(&self, table: &Table, first_lives: bool) -> BTreeSet<Entry> {
        let mut found = self.found();
        let first = table.entry(self.first);
        // The system gives an id again only when no group has it as its name. So a process with the id of the ended first one says that
        // the group is not ours any more.
        let ours = first_lives || first.is_none();
        let group = table.group(self.first).filter(|_| ours);
        let roots = first.filter(|_| first_lives).into_iter().chain(group);
        let living = table.with_children(roots.chain(found.iter().copied()));
        found.extend(&living);
        living
    }

    fn found(&self) -> MutexGuard<'_, BTreeSet<Entry>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn signal<'a>(entries: impl IntoIterator<Item = &'a Entry>, signal: Signal) {
    for entry in entries {
        if let Some(id) = pid(entry.id) {
            // It ended since the last look, or it belongs to somebody else.
            let _ = kill_process(id, signal);
        }
    }
}
