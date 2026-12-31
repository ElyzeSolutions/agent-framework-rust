//! `IsolationKeyScopedAgentSessionStoreFactoryTests.cs`

use agent_framework_core::StopToken;
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_testkit::ScriptedAgent;

#[tokio::test]
async fn create_store_with_key_does_not_ask_provider_async() {
    let state = AgentState::new(ScriptedAgent::saying("ok"));
    let key = state.key(&Owner::new("captured").unwrap(), "conversation");
    let key = key.unwrap();

    state.session(&key).await.unwrap();

    assert_eq!(key.owners()["user"], "captured");
    let stored = state.session_store().load(&key).await.unwrap();
    assert!(stored.is_some());
}

#[tokio::test]
async fn create_store_async_replaces_isolation_key_supplied_by_caller_async() {
    let state = AgentState::new(ScriptedAgent::saying("ok"));
    let (alice, bob) = (Owner::new("alice").unwrap(), Owner::new("bob").unwrap());

    // The caller can only write the id, whatever it looks like.
    let key = state.key(&alice, "user=bob:conversation").unwrap();
    state.session(&key).await.unwrap();

    assert_eq!(key.owners()["user"], "alice");
    let of_bob = state.key(&bob, "user=bob:conversation").unwrap();
    let found = state.open_known(&of_bob, &StopToken::new()).await.unwrap();
    assert!(found.is_none());
}
