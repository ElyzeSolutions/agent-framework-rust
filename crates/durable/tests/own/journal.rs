//! The notes about a turn that is not finished.

mod files;
mod killed;
mod rules;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_durable::journal::{Claim, JournalStore, TurnJournal, TurnKey};
use agent_framework_durable::{FileJournal, Journal, MemoryJournal};
use agent_framework_testkit::ManualClock;
use tempfile::TempDir;

/// Each store that the crate has.
fn stores() -> (TempDir, Vec<Arc<dyn JournalStore>>) {
    let folder = tempfile::tempdir().unwrap();
    let files = FileJournal::new(folder.path().join("notes")).unwrap();
    (
        folder,
        vec![Arc::new(MemoryJournal::new()), Arc::new(files)],
    )
}

fn journal(store: Arc<dyn JournalStore>) -> (Journal, ManualClock) {
    let clock = ManualClock::new();
    let journal = Journal::new(store).with_clock(Arc::new(clock.clone()));
    (journal, clock)
}

fn key() -> TurnKey {
    TurnKey::new("@dafx-writer@k1", "c1")
}

fn ours(claim: Claim) -> Arc<TurnJournal> {
    match claim {
        Claim::Ours(turn) => turn,
        other => panic!("{other:?}"),
    }
}

/// The right of a dead worker is over.
fn wait(clock: &ManualClock) {
    clock.advance(Duration::from_secs(61));
}
