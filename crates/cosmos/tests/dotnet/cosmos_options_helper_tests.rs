//! `CosmosOptionsHelperTests.cs`: the name of the program in each request.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ContextProvider, HistoryStore};
use agent_framework_cosmos::{
    CosmosClient, CosmosHistory, CosmosMemory, Embedder, Environment, MemoryStore, RestClient,
};
use http::HeaderValue;

use super::{credentials, owned, session, simple};
use crate::support::Fake;

const VERSION: &str = env!("CARGO_PKG_VERSION");

async fn name_of_a_history() -> String {
    let fake = Fake::new();
    let [key, _] = credentials();
    let store = owned(&fake, "messages", key).build().unwrap();
    store.load(&session()).await.unwrap();
    let names: Vec<_> = fake
        .seen()
        .iter()
        .map(|seen| seen.header("user-agent").to_owned())
        .collect();
    assert!(names.iter().all(|name| *name == names[0]));
    names[0].clone()
}

struct NoVectors;

impl Embedder for NoVectors {
    fn embed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<f32>>> {
        Box::pin(async { panic!("nothing to search") })
    }
}

/// The memory builds its client in the same way, but over a real connection. So the fake gets the name that the builder gives.
async fn name_of_a_memory() -> String {
    let fake = Fake::new();
    let service = fake.clone();
    let memory = CosmosMemory::builder()
        .environment(Environment::empty())
        .cosmos_endpoint(super::ENDPOINT)
        .foundry_endpoint("https://test.ai.azure.com")
        .embedding_model("e")
        .chat_model("c")
        .client_factory(move |connection| {
            let name = HeaderValue::from_str(&connection.user_agent).unwrap();
            let client = RestClient::over(service.clone()).with_user_agent(name);
            let database = connection.cosmos_database;
            Ok(Arc::new(MemoryStore::new(
                Arc::new(client),
                database,
                Arc::new(NoVectors),
            )))
        })
        .build()
        .unwrap();
    assert_eq!(memory.id(), "cosmos_memory");
    memory.open().await.unwrap();
    fake.seen()[0].header("user-agent").to_owned()
}

#[tokio::test]
async fn create_options_sets_application_name_with_component_and_version() {
    let name = name_of_a_history().await;
    assert!(name.starts_with("agent-framework-rust/"), "{name}");
}

#[tokio::test]
async fn create_options_different_components_produce_different_names() {
    let (history, memory) = (name_of_a_history().await, name_of_a_memory().await);
    assert_ne!(history, memory);
    assert!(!history.contains("memory"));
    assert!(memory.contains("azure-cosmos-memory"));
}

/// A client that the program makes itself, without a name.
#[tokio::test]
async fn ensure_application_name_sets_name_when_client_has_none() {
    let fake = Fake::new();
    let store: CosmosHistory = simple(&fake);
    store.load(&session()).await.unwrap();
    assert!(
        fake.seen()[0]
            .header("user-agent")
            .starts_with("agent-framework-rust/")
    );
    // A name of the program stays.
    let client = RestClient::over(fake.clone());
    let client = client.with_user_agent(HeaderValue::from_static("my-program"));
    fake.forget();
    client.create_database("db1").await.unwrap();
    assert_eq!(fake.seen()[0].header("user-agent"), "my-program");
}

#[tokio::test]
async fn create_options_application_name_contains_version() {
    for name in [name_of_a_history().await, name_of_a_memory().await] {
        assert!(
            name.split(' ')
                .all(|part| part.ends_with(&format!("/{VERSION}"))),
            "{name}"
        );
    }
}
