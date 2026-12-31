//! The memory service on the containers of the Python toolkit.

mod embedding;
mod learning;
mod reading;
mod turns;

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_cosmos::{Embedder, Environment, MemoryClient, MemoryStore, MemoryTurn};

use crate::support::Fake;

/// Meaning is one of two directions: everything about food, and the rest.
pub struct Meaning;

pub fn vector(text: &str) -> Vec<f32> {
    if text.contains("food") {
        vec![1.0, 0.1]
    } else {
        vec![0.1, 1.0]
    }
}

impl Embedder for Meaning {
    fn embed<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<f32>>> {
        Box::pin(async move { Ok(vector(text)) })
    }
}

/// A store with its containers.
async fn store(fake: &Fake) -> MemoryStore {
    let store = MemoryStore::new(fake.client(), "db1", Arc::new(Meaning));
    let store = store
        .with_environment(Environment::empty())
        .with_dimensions(2);
    store.create_memory_store().await.unwrap();
    fake.forget();
    store
}

fn turn(user: &str, thread: &str, text: &str) -> MemoryTurn {
    MemoryTurn {
        user_id: user.into(),
        thread_id: thread.into(),
        role: "user".into(),
        content: text.into(),
    }
}
