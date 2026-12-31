//! The state of two users, two sandboxes and two requests at the same time.

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_core::Session;
use agent_framework_foundry_hosting::{
    FoundrySessions, HttpStateStores, MemoryStateStores, RequestContext, RequestScope,
    SessionStores, StateStores, WriteRule, is_session_conflict,
};
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::{Value, json};

use super::sessions::key;
use crate::recorder::Recorder;
use crate::request::{call, config, context, scope};

/// The sessions of a request in the service.
fn hosted(stores: impl StateStores + 'static, request: &RequestContext) -> Arc<dyn SessionStore> {
    named(stores, "agent_sessions", request)
}

fn named(
    stores: impl StateStores + 'static,
    name: &str,
    request: &RequestContext,
) -> Arc<dyn SessionStore> {
    let sessions = FoundrySessions::new(Arc::new(stores)).with_name(name);
    sessions
        .unwrap()
        .for_request(Some(&scope(request)), request)
}

fn with(name: &str, value: impl Into<Value>) -> Session {
    let session = Session::new();
    session.set(name, value.into());
    session
}

fn value(session: Option<Session>, name: &str) -> Option<Value> {
    session?.get(name).unwrap()
}

#[tokio::test]
async fn test_hosted_invocation_store_is_scoped_and_ignores_legacy_state() {
    let (stores, request) = (MemoryStateStores::new(), call("call-1"));
    let id = r#"["sandbox-1","user-1"]"#;
    let old = json!({"session_id": id, "state": {"legacy": true}});
    let legacy = stores.open("invocation_sessions", None).await.unwrap();
    let old = old.as_object().unwrap();
    let written = legacy.put(id, old.clone(), WriteRule::New, None).await;
    written.unwrap();

    let invocations = named(stores.clone(), "invocation_sessions", &request);
    let responses = hosted(stores.clone(), &request);
    assert!(invocations.load(&key(id)).await.unwrap().is_none());
    assert!(responses.load(&key(id)).await.unwrap().is_none());

    invocations
        .save(&key(id), &with("new", true))
        .await
        .unwrap();
    let restored = named(stores.clone(), "invocation_sessions", &request);
    let restored = restored.load(&key(id)).await.unwrap().unwrap();
    assert_eq!(
        Value::Object(restored.state().unwrap()),
        json!({"new": true})
    );
    assert!(responses.load(&key(id)).await.unwrap().is_none());
    let kept = legacy.get(id, None).await.unwrap().unwrap();
    assert_eq!(kept.value, *old);
}

#[tokio::test]
async fn test_deleted_hosted_agent_session_can_be_recreated_with_the_same_store() {
    let (stores, id) = (MemoryStateStores::new(), key("conversation-1"));
    let sessions = hosted(stores.clone(), &call("call-1"));
    sessions.save(&id, &with("turn", 1)).await.unwrap();
    assert!(sessions.load(&id).await.unwrap().is_some());
    sessions.delete(&id).await.unwrap();
    sessions.save(&id, &with("turn", 2)).await.unwrap();
    let current = hosted(stores, &call("call-1")).load(&id).await.unwrap();
    assert_eq!(value(current, "turn"), Some(json!(2)));
}

#[test]
fn test_hosted_store_providers_reject_missing_platform_identity() {
    for (platform, request, user, call) in [
        ("", "sandbox-1", Some("user"), Some("call")),
        ("sandbox-1", "other-sandbox", Some("user"), Some("call")),
        ("sandbox-1", "sandbox-1", None, Some("call")),
        ("sandbox-1", "sandbox-1", Some("user"), None),
    ] {
        let context = context(call, user, request);
        // Each store of the service needs a scope, and there is none.
        assert!(RequestScope::new(&config(true, platform), &context, None).is_err());
    }
}

#[tokio::test]
async fn test_hosted_scope_does_not_read_existing_unscoped_agent_session() {
    let (stores, request) = (MemoryStateStores::new(), call("call-1"));
    let legacy = FoundrySessions::new(Arc::new(stores.clone())).for_request(None, &request);
    let id = key("response-1");
    legacy.save(&id, &with("turn_count", 1)).await.unwrap();
    let scoped = hosted(stores, &request);
    assert!(scoped.load(&id).await.unwrap().is_none());
    assert!(scoped.load(&id).await.unwrap().is_none());
    assert!(legacy.load(&id).await.unwrap().is_some());
}

#[tokio::test]
async fn test_hosted_session_rejects_a_stale_etag_without_overwriting_the_winner() {
    let (stores, id) = (MemoryStateStores::new(), key("conversation-1"));
    let first = hosted(stores.clone(), &call("call-1"));
    let second = hosted(stores.clone(), &call("call-2"));
    assert!(first.load(&id).await.unwrap().is_none());
    first.save(&id, &Session::new()).await.unwrap();
    let winner = first.load(&id).await.unwrap().unwrap();
    let loser = second.load(&id).await.unwrap().unwrap();
    winner.set("winner", true);
    loser.set("winner", false);
    first.save(&id, &winner).await.unwrap();
    let error = second.save(&id, &loser).await.unwrap_err();
    assert!(is_session_conflict(&error));
    let text = "Another request advanced this agent session";
    assert!(error.to_string().contains(text));
    let current = hosted(stores, &call("call-3")).load(&id).await.unwrap();
    assert_eq!(value(current, "winner"), Some(json!(true)));
}

#[tokio::test]
async fn test_concurrent_new_hosted_sessions_conflict_on_create() {
    let (stores, id) = (MemoryStateStores::new(), key("conversation-1"));
    let first = hosted(stores.clone(), &call("call-1"));
    let second = hosted(stores, &call("call-2"));
    assert!(first.load(&id).await.unwrap().is_none());
    assert!(second.load(&id).await.unwrap().is_none());
    first.save(&id, &Session::new()).await.unwrap();
    let error = second.save(&id, &Session::new()).await.unwrap_err();
    assert!(is_session_conflict(&error));
}

#[tokio::test]
async fn test_hosted_previous_response_load_saves_a_new_key_without_predecessor_cas() {
    let stores = MemoryStateStores::new();
    let (one, two) = (key("response-1"), key("response-2"));
    let first = hosted(stores.clone(), &call("call-1"));
    first.save(&one, &with("turn_count", 1)).await.unwrap();
    let next = hosted(stores.clone(), &call("call-2"));
    let continued = next.load(&one).await.unwrap().unwrap();
    continued.set("turn_count", 2);
    next.save(&two, &continued).await.unwrap();
    let reader = hosted(stores, &call("call-3"));
    let previous = reader.load(&one).await.unwrap();
    assert_eq!(value(previous, "turn_count"), Some(json!(1)));
    let current = reader.load(&two).await.unwrap();
    assert_eq!(value(current, "turn_count"), Some(json!(2)));
}

#[tokio::test]
async fn test_loaded_session_without_an_etag_fails_closed() {
    let service = FakeTransport::new()
        .reply(HttpReply::json(&json!({"name": "agent_sessions"})))
        .reply(HttpReply::json(&json!({"value": {}, "etag": ""})));
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    let sessions = hosted(stores, &call("call-1"));
    let error = sessions.load(&key("conversation-1")).await.unwrap_err();
    assert!(error.to_string().contains("without an ETag"));
    assert_eq!(service.sent().len(), 2);
}

#[tokio::test]
async fn user_and_sandbox_are_not_in_the_name_of_a_store() {
    let stores = Recorder::default();
    for (call, sandbox) in [
        ("call-1", "../sandbox/".repeat(100)),
        ("call-2", "other-sandbox".to_owned()),
    ] {
        let request = context(Some(call), Some("user-1"), &sandbox);
        let sessions = hosted(stores.clone(), &request);
        sessions
            .save(&key("response-1"), &Session::new())
            .await
            .unwrap();
    }
    let log = stores.log();
    let names = || log.iter().filter(|line| line.starts_with("open "));
    assert_eq!(names().count(), 2);
    for name in names() {
        assert!(!name.contains("user-1") && !name.contains("sandbox"));
        assert!(name.starts_with("open agent_sessions/v2/") && name.len() <= 128);
    }
    assert_ne!(log[0], log[2]);
    assert!(log[1].ends_with("by call-1") && log[3].ends_with("by call-2"));
}
