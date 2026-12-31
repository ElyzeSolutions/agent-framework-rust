//! `AgentHostBuilderExtensionsTests.cs`

use std::sync::Arc;

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::{Session, StopToken};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_testkit::ScriptedAgent;

#[tokio::test]
async fn with_session_store_registers_configured_store_and_isolation_async() {
    let store: Arc<dyn SessionStore> = Arc::new(MemorySessionStore::new());
    let agent = ScriptedAgent::saying("ok").with_info(|info| info.name = Some("test-agent".into()));
    let known = Session::with_id("known");
    let key = SessionKey::new("session-1").unwrap();
    let key = key.with("agent", "test-agent").unwrap();
    let key = key.with("user", "tenant-1").unwrap();
    store.save(&key, &known).await.unwrap();

    let state = AgentState::new(agent).sessions(Arc::clone(&store));
    let of_run = state.key(&Owner::new("tenant-1").unwrap(), "session-1");
    let session = state.open_known(&of_run.unwrap(), &StopToken::new()).await;

    assert!(Arc::ptr_eq(state.session_store(), &store));
    assert_eq!(session.unwrap().unwrap().session().id(), "known");
}

#[tokio::test]
async fn with_in_memory_session_store_restores_session_across_scopes_async() {
    let state = AgentState::from_factory_each_time("test-agent", || {
        std::future::ready(Ok(ScriptedAgent::saying("ok")))
    });
    let key = state
        .key(&Owner::new("local-caller").unwrap(), "conversation")
        .unwrap();
    let stop = StopToken::new();
    {
        let session = state.open(&key, &stop).await.unwrap();
        state.agent().await.unwrap();
        session.session().set("marker", "persisted".to_owned());
        session.save().await.unwrap();
    }

    state.agent().await.unwrap();
    let restored = state.open_known(&key, &stop).await.unwrap().unwrap();

    let marker: Option<String> = restored.session().get("marker").unwrap();
    assert_eq!(marker.as_deref(), Some("persisted"));
}
