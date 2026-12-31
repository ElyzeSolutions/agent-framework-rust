//! Scopes that a function chooses for each session.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{AgentResponse, ErrorKind, Message, Result};
use agent_framework_core::{ContextProvider, Session};
use agent_framework_mem0::{Mem0Provider, MemoryScope, MemoryScopes};
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::{Value, json};

use crate::support::{platform, turn};

fn both(scope: &MemoryScope) -> MemoryScopes {
    MemoryScopes::new(scope.clone()).with_search(scope.clone())
}

fn thread(id: &str) -> MemoryScope {
    MemoryScope::new().with_thread(id)
}

fn provider(service: &FakeTransport, scope: &MemoryScope) -> Mem0Provider {
    let scope = scope.clone();
    platform(service).scopes_of(move |_| both(&scope))
}

/// A session that a store loaded, with this state of the provider.
fn restored(state: &Value) -> Session {
    let json = json!({"type": "session", "session_id": "s", "state": {"mem0": state}});
    serde_json::from_value(json).unwrap()
}

fn assert_refused(service: &FakeTransport, result: Result<()>) {
    assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

async fn ask(provider: &Mem0Provider, session: &Session) -> Result<()> {
    let mut turn = turn(session, vec![Message::user("Q?")]);
    provider.before_run(&mut turn).await
}

#[tokio::test]
async fn state_initializer_is_called_once_and_stored_in_state_bag_async() {
    let service = FakeTransport::new().otherwise(HttpReply::json(&json!([])));
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let provider = platform(&service).scopes_of(move |_| {
        counter.fetch_add(1, Ordering::Relaxed);
        both(&MemoryScope::new().with_application("app"))
    });
    let session = Session::new();
    ask(&provider, &session).await.unwrap();
    // A session that was saved in between keeps its scopes.
    let saved = serde_json::to_string(&session).unwrap();
    ask(&provider, &serde_json::from_str(&saved).unwrap())
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(service.sent().len(), 2);
}

#[tokio::test]
async fn state_initializer_throws_when_scopes_are_empty_async() {
    let service = FakeTransport::new();
    let session = Session::new();
    let result = provider(&service, &MemoryScope::new())
        .clear(&session)
        .await;
    assert_refused(&service, result);
    assert!(!session.contains("mem0"));
}

#[tokio::test]
async fn state_initializer_throws_when_scope_ids_are_blank_async() {
    for blank in ["", " "] {
        let service = FakeTransport::new();
        let result = provider(&service, &thread(blank))
            .clear(&Session::new())
            .await;
        assert_refused(&service, result);
    }
}

#[tokio::test]
async fn clear_stored_memories_async_throws_when_restored_state_has_blank_scope_ids_async() {
    for blank in ["", " "] {
        let service = FakeTransport::new();
        let session = restored(&json!({"storage": {"thread_id": blank}}));
        let result = provider(&service, &thread("tid")).clear(&session).await;
        assert_refused(&service, result);
    }
}

#[tokio::test]
async fn clear_stored_memories_async_throws_when_restored_state_has_empty_scopes_async() {
    let service = FakeTransport::new();
    let session = restored(&json!({"storage": {}, "search": {}}));
    let result = provider(&service, &thread("tid")).clear(&session).await;
    assert_refused(&service, result);
}

#[tokio::test]
async fn invoking_async_throws_when_restored_state_has_empty_search_scope_async() {
    let service = FakeTransport::new();
    let session = restored(&json!({"storage": {"thread_id": "tid"}, "search": {}}));
    let result = ask(&provider(&service, &thread("tid")), &session).await;
    assert_refused(&service, result);
}

#[tokio::test]
async fn invoked_async_throws_when_restored_state_has_empty_storage_scope_async() {
    let service = FakeTransport::new();
    let session = restored(&json!({"storage": {}, "search": {"thread_id": "tid"}}));
    let turn = turn(&session, vec![Message::user("Hello")]);
    let turn = turn.finish(AgentResponse::new(vec![Message::assistant("Hi")]));
    let result = provider(&service, &thread("tid")).after_run(&turn).await;
    assert_refused(&service, result);
}

#[tokio::test]
async fn state_keys_can_be_configured_via_options_async() {
    let service = FakeTransport::new().reply(HttpReply::json(&json!([])));
    let scope = MemoryScope::new().with_application("app");
    let provider = provider(&service, &scope).with_id("MyCustomKey");
    let session = Session::new();
    ask(&provider, &session).await.unwrap();
    let state: Option<MemoryScopes> = session.get("MyCustomKey").unwrap();
    assert_eq!(state, Some(both(&scope)));
}
