//! The processes of this computer and who started them.

use std::collections::{BTreeMap, BTreeSet};

use rustix::process::Pid;
use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

/// A process. The system gives an id again after some time, so the start time belongs to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Entry {
    pub(super) id: u32,
    started: u64,
}

struct Row {
    started: u64,
    parent: Option<u32>,
    group: Option<u32>,
}

/// The processes at one moment. Processes that ended and only wait for their parent are not in it.
pub(super) struct Table(BTreeMap<u32, Row>);

impl Table {
    pub(super) fn read() -> Self {
        let mut system = System::new();
        let what = ProcessRefreshKind::nothing().without_tasks();
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
        let living = system.processes().iter().filter(|(_, process)| {
            !matches!(
                process.status(),
                ProcessStatus::Zombie | ProcessStatus::Dead
            )
        });
        let rows = living.map(|(id, process)| {
            let id = id.as_u32();
            let row = Row {
                started: process.start_time(),
                parent: process.parent().map(sysinfo::Pid::as_u32),
                group: group_of(id),
            };
            (id, row)
        });
        Self(rows.collect())
    }

    /// The process with this id.
    pub(super) fn entry(&self, id: u32) -> Option<Entry> {
        let row = self.0.get(&id)?;
        Some(Entry {
            id,
            started: row.started,
        })
    }

    /// Whether this very process still runs.
    pub(super) fn has(&self, entry: Entry) -> bool {
        self.entry(entry.id) == Some(entry)
    }

    /// All processes of a group.
    pub(super) fn group(&self, group: u32) -> impl Iterator<Item = Entry> {
        let rows = self.0.iter();
        let rows = rows.filter(move |(_, row)| row.group == Some(group));
        rows.map(|(id, row)| Entry {
            id: *id,
            started: row.started,
        })
    }

    /// These processes and everything that they started.
    pub(super) fn with_children(&self, roots: impl IntoIterator<Item = Entry>) -> BTreeSet<Entry> {
        let mut children: BTreeMap<u32, Vec<Entry>> = BTreeMap::new();
        for (id, row) in &self.0 {
            if let Some(parent) = row.parent {
                let entry = Entry {
                    id: *id,
                    started: row.started,
                };
                children.entry(parent).or_default().push(entry);
            }
        }
        let mut found = BTreeSet::new();
        let mut open: Vec<Entry> = roots.into_iter().filter(|root| self.has(*root)).collect();
        while let Some(entry) = open.pop() {
            if found.insert(entry) {
                open.extend(children.get(&entry.id).into_iter().flatten());
            }
        }
        found
    }
}

/// The group of a process. The file is read directly, because a process from outside of a container has the group 0 in it, and `rustix`
/// does not expect that.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn group_of(id: u32) -> Option<u32> {
    let text = std::fs::read(format!("/proc/{id}/stat")).ok()?;
    // The name of the program is in parentheses and can have every letter in it. Then come the state, the parent and the group.
    let name_end = text.iter().rposition(|byte| *byte == b')')?;
    let rest = std::str::from_utf8(text.get(name_end + 1..)?).ok()?;
    rest.split_ascii_whitespace().nth(2)?.parse().ok()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn group_of(id: u32) -> Option<u32> {
    let group = rustix::process::getpgid(Some(pid(id)?)).ok()?;
    u32::try_from(group.as_raw_nonzero().get()).ok()
}

/// The id for a call of the system. The ids 0 and 1 are not ours, and as a group they mean something else.
pub(super) fn pid(id: u32) -> Option<Pid> {
    let id = i32::try_from(id).ok().filter(|id| *id > 1)?;
    Pid::from_raw(id)
}
