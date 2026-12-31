//! `packages/core/tests/core/test_harness_file_memory.py`, one module for each topic.

mod isolation;
mod names;
mod notes;
mod provider;

use std::sync::Arc;

use agent_framework_core::{Session, Turn};
use agent_framework_harness::FileMemoryProvider;
use agent_framework_harness::files::{FileStore, MemoryFileStore};
use serde_json::{Value, json};

use crate::support::{call, call_json, turn};

fn memory() -> Arc<MemoryFileStore> {
    Arc::new(MemoryFileStore::new())
}

/// The tools of a provider that has only a store.
async fn notes(store: Arc<dyn FileStore>) -> Turn {
    let provider = FileMemoryProvider::new(store);
    turn(&provider, &Session::with_id("session-1")).await
}

async fn save(turn: &Turn, name: &str, content: &str) -> String {
    let file = json!({"file_name": name, "content": content});
    call(turn, "file_memory_write", file).await
}

async fn read(turn: &Turn, name: &str) -> String {
    call(turn, "file_memory_read", json!({"file_name": name})).await
}

async fn delete(turn: &Turn, name: &str) -> String {
    call(turn, "file_memory_delete", json!({"file_name": name})).await
}

async fn list(turn: &Turn) -> Value {
    call_json(turn, "file_memory_ls", json!({})).await
}
