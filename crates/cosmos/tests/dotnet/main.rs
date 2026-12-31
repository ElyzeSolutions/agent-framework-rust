//! Tests of the .NET project `Microsoft.Agents.AI.CosmosNoSql.UnitTests` for behavior that no Python test covers.
#![cfg(test)]

mod cosmos_chat_history_provider_max_batch_size_tests;
mod cosmos_chat_history_provider_partition_key_tests;
mod cosmos_chat_history_provider_tests;
mod cosmos_checkpoint_store_persistence_tests;
mod cosmos_checkpoint_store_tests;
mod cosmos_db_extensions_tests;
mod cosmos_options_helper_tests;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "each test program uses another part of the fake")]
mod support;

use std::sync::Arc;

use agent_framework_core::types::Message;
use agent_framework_core::{BoxFuture, HistoryStore, Session};
use agent_framework_cosmos::{
    CosmosCheckpointStorage, CosmosHistory, CosmosHistoryBuilder, Credential, Environment, Owner,
    TokenCredential,
};
use agent_framework_workflows::WorkflowCheckpoint;

use crate::support::Fake;

const ENDPOINT: &str = "https://account.documents.azure.com:443/";
/// "key-123" in base64.
const KEY: &str = "a2V5LTEyMw==";

/// A store with a client of the program.
fn builder(fake: &Fake, container: &str) -> CosmosHistoryBuilder {
    let builder = CosmosHistory::builder().client(fake.client());
    let builder = builder.environment(Environment::empty());
    builder.database("db1").container(container)
}

/// A store with its own client.
fn owned(fake: &Fake, container: &str, credential: Credential) -> CosmosHistoryBuilder {
    CosmosHistory::builder()
        .environment(Environment::empty())
        .endpoint(ENDPOINT)
        .transport(Arc::new(fake.clone()))
        .credential(credential)
        .database("db1")
        .container(container)
}

fn simple(fake: &Fake) -> CosmosHistory {
    builder(fake, "messages").build().unwrap()
}

/// A checkpoint storage with a client of the program.
fn checkpoints(fake: &Fake) -> CosmosCheckpointStorage {
    let builder = CosmosCheckpointStorage::builder().client(fake.client());
    let builder = builder.environment(Environment::empty());
    let builder = builder.database("db1").container("checkpoints");
    builder.build().unwrap()
}

fn checkpoint_after(id: &str, previous: Option<&str>, day: u32) -> WorkflowCheckpoint {
    let mut one = WorkflowCheckpoint::new("run", "graph");
    one.checkpoint_id = id.into();
    one.previous_checkpoint_id = previous.map(Into::into);
    one.timestamp = format!("2025-01-0{day}T00:00:00+00:00");
    one
}

/// The three levels of .NET: tenant, user, session.
fn hierarchical(fake: &Fake, user: &'static str) -> CosmosHistory {
    let builder = builder(fake, "threads").owner(move |_| Ok(owner(user)));
    builder.build().unwrap()
}

fn owner(user: &str) -> Owner {
    Owner {
        tenant_id: "tenant".into(),
        user_id: user.into(),
    }
}

fn session() -> Session {
    Session::with_id("conversation")
}

fn numbered(count: usize) -> Vec<Message> {
    let text = |index| Message::user(format!("Message {index}"));
    (1..=count).map(text).collect()
}

async fn texts(store: &CosmosHistory, session: &Session) -> Vec<String> {
    let messages = store.load(session).await.unwrap();
    messages.iter().map(Message::text).collect()
}

struct Token;

impl TokenCredential for Token {
    fn token<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<String, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async { Ok("token".into()) })
    }
}

/// The two ways to sign.
fn credentials() -> [Credential; 2] {
    [Credential::key(KEY).unwrap(), Credential::token(Token)]
}
