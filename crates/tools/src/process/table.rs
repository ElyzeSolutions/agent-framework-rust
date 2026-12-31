//! The processes of this computer and who started them.

use std::collections::{BTreeMap, BTreeSet};

use rustix::process::Pid;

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
        Self(rows())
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

/// The files of the system are read directly, one after the other. `sysinfo` keeps a file open for each process of the computer until the
/// whole table goes away, and it raises the limit for open files of the program that uses this crate. Then a new program can fail to start
/// with "Too many open files", when a few trees end at the same time.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn rows() -> BTreeMap<u32, Row> {
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let ids = entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
    // A process that ended since then has no file any more.
    ids.filter_map(|id| Some((id, row(&std::fs::read(format!("/proc/{id}/stat")).ok()?)?)))
        .collect()
}

/// The row of a process that lives, from its file `stat`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn row(stat: &[u8]) -> Option<Row> {
    // The name of the program is in parentheses and can have every letter in it.
    let name_end = stat.iter().rposition(|byte| *byte == b')')?;
    let rest = std::str::from_utf8(stat.get(name_end + 1..)?).ok()?;
    let mut fields = rest.split_ascii_whitespace();
    let state = fields.next()?;
    if matches!(state, "Z" | "X" | "x") {
        return None;
    }
    // A process from outside of a container has the parent 0 and the group 0.
    let mut id = || Some(fields.next()?.parse().ok().filter(|id| *id != 0));
    let (parent, group) = (id()?, id()?);
    // It is the field 22 of the file, and the group is the field 5.
    let started = fields.nth(16)?.parse().ok()?;
    Some(Row {
        started,
        parent,
        group,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn rows() -> BTreeMap<u32, Row> {
    use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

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
        let group = pid(id).and_then(|id| rustix::process::getpgid(Some(id)).ok());
        let row = Row {
            started: process.start_time(),
            parent: process.parent().map(sysinfo::Pid::as_u32),
            group: group.and_then(|group| u32::try_from(group.as_raw_nonzero().get()).ok()),
        };
        (id, row)
    });
    rows.collect()
}

/// The id for a call of the system. The ids 0 and 1 are not ours, and as a group they mean something else.
pub(super) fn pid(id: u32) -> Option<Pid> {
    let id = i32::try_from(id).ok().filter(|id| *id > 1)?;
    Pid::from_raw(id)
}
