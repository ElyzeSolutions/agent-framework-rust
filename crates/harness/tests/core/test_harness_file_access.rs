//! `packages/core/tests/core/test_harness_file_access.py`, one module for each topic.

mod approvals;
mod delete;
mod directories;
mod disk;
mod edits;
mod grep;
mod limits;
mod links;
mod memory;
mod plain_store;
mod provider;
mod scoped;
mod values;

use std::sync::Arc;

use agent_framework_core::{Session, Turn};
use agent_framework_harness::FileAccessProvider;
use agent_framework_harness::files::{DiskFileStore, FileStore, MemoryFileStore};
use tempfile::TempDir;

use crate::support::turn;

/// The tools of a provider that has only a store.
async fn tools(store: Arc<dyn FileStore>) -> Turn {
    turn(
        &FileAccessProvider::new(store),
        &Session::with_id("session-1"),
    )
    .await
}

fn memory() -> Arc<MemoryFileStore> {
    Arc::new(MemoryFileStore::new())
}

/// An empty folder and a store in it.
fn disk() -> (TempDir, DiskFileStore) {
    let folder = tempfile::tempdir().unwrap();
    let store = DiskFileStore::new(folder.path()).unwrap();
    (folder, store)
}
