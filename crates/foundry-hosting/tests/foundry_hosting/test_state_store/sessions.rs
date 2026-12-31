//! One session store at a time.

use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_foundry_hosting::{
    CallId, FoundrySessionStore, FoundrySessions, MemoryStateStores, RequestContext, SessionStores,
};
use serde_json::to_value;

use crate::recorder::Recorder;
use crate::request::{call, scope};

pub(super) fn key(id: &str) -> SessionKey {
    SessionKey::new(id).unwrap()
}

/// The sessions of a request without a scope.
fn store(stores: &Recorder) -> FoundrySessionStore {
    FoundrySessionStore::new(Arc::new(stores.clone()), Some(CallId::new("call-1")))
}

fn session(id: &str) -> Session {
    let session = Session::with_id(id);
    session.set("turn_count", 2);
    session
}

#[tokio::test]
async fn test_set_agent_session_uses_scoped_store() {
    let stores = Recorder::default();
    let session = session("agent-session-1");
    let store = store(&stores);
    store
        .save(&key("storage-session-1"), &session)
        .await
        .unwrap();
    let expected = [
        "open agent_sessions by call-1",
        "set storage-session-1 by call-1",
    ];
    assert_eq!(stores.log(), expected);
}

#[tokio::test]
async fn test_agent_session_provider_selects_a_separate_logical_store() {
    let stores = Recorder::default();
    let sessions = FoundrySessions::new(Arc::new(stores.clone()));
    let sessions = sessions.with_name("invocation_sessions").unwrap();
    let store = sessions.for_request(None, &call("call-1"));
    let session = Session::with_id("runtime-id");
    store.save(&key("storage-key"), &session).await.unwrap();
    assert_eq!(stores.log()[0], "open invocation_sessions by call-1");
    let saved = store.load(&key("storage-key")).await.unwrap().unwrap();
    assert_eq!(saved.id(), "runtime-id");
}

#[test]
fn test_session_store_name_must_be_nonempty() {
    for name in ["", " \t"] {
        let sessions = FoundrySessions::new(Arc::new(MemoryStateStores::new()));
        let error = sessions.with_name(name).unwrap_err();
        let text = "store_name must be a non-empty string";
        assert!(error.to_string().contains(text));
    }
}

#[tokio::test]
async fn test_get_agent_session_returns_deserialized_session() {
    let stores = Recorder::default();
    let session = session("agent-session-1");
    let id = key("storage-session-1");
    store(&stores).save(&id, &session).await.unwrap();
    let loaded = store(&stores).load(&id).await.unwrap().unwrap();
    assert_eq!(to_value(&loaded).unwrap(), to_value(&session).unwrap());
    assert_ne!(loaded, session);
    let last = stores.log().split_off(2);
    let expected = [
        "open agent_sessions by call-1",
        "get storage-session-1 by call-1",
    ];
    assert_eq!(last, expected);
}

#[tokio::test]
async fn test_get_missing_agent_session_returns_none() {
    let loaded = store(&Recorder::default()).load(&key("missing")).await;
    assert!(loaded.unwrap().is_none());
}

#[tokio::test]
async fn test_delete_agent_session_is_idempotent() {
    let stores = Recorder::default();
    store(&stores)
        .delete(&key("storage-session-1"))
        .await
        .unwrap();
    assert_eq!(stores.log()[1], "delete storage-session-1 by call-1");
}

#[tokio::test]
async fn test_agent_session_storage_provider_uses_foundry_store() {
    for is_hosted in [true, false] {
        let stores = Recorder::default();
        let sessions = FoundrySessions::new(Arc::new(stores.clone()));
        let request = call("call-1");
        let scope = is_hosted.then(|| scope(&request));
        let store = sessions.for_request(scope.as_ref(), &request);
        assert!(store.load(&key("session")).await.unwrap().is_none());
        let name = scope.map_or_else(
            || "agent_sessions".to_owned(),
            |scope| format!("agent_sessions/v2/{}", scope.storage_key()),
        );
        assert_eq!(stores.log()[0], format!("open {name} by call-1"));
    }
}

#[tokio::test]
async fn test_agent_session_storage_provider_creates_request_scoped_storage() {
    let stores = Recorder::default();
    let sessions = FoundrySessions::new(Arc::new(stores.clone()));
    let requests: [RequestContext; 2] = [call("call-1"), call("call-2")];
    for request in &requests {
        let store = sessions.for_request(None, request);
        store.load(&key("session")).await.unwrap();
    }
    let log = stores.log();
    assert_eq!(log[1], "get session by call-1");
    assert_eq!(log[3], "get session by call-2");
}
