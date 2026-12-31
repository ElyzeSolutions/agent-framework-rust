//! Who the caller is.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, Endpoint, MemorySnapshots, Refusal, RequestFacts, SnapshotStore,
    ThreadKey, ThreadSnapshot,
};
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{BoxFuture, Tool};
use agent_framework_testkit::{FakeClient, tool};
use http::StatusCode;

use crate::support::*;

fn simple() -> AgUiAgent {
    AgUiAgent::new(Stub::new(&updates(&[said("Hi")])))
}

fn keeping(store: impl SnapshotStore + 'static) -> AgUiAgent {
    let stub = Stub::new(&updates(&[said("Hi")]));
    AgUiAgent::with_options(stub, AgUiOptions::new().snapshots(store))
}

/// `require_api_key`, and the person whose key it is.
fn protected(seen: &Arc<Mutex<Vec<String>>>) -> Endpoint {
    let seen = Arc::clone(seen);
    let endpoint = Endpoint::builder(simple()).scope(move |caller| {
        let seen = Arc::clone(&seen);
        async move {
            let key = caller.parts.headers.get("x-api-key");
            if key.is_none_or(|key| key != "secret-key") {
                return Err(Refusal::new(StatusCode::UNAUTHORIZED, "Unauthorized"));
            }
            tokio::task::yield_now().await;
            seen.lock().unwrap().push("principal-a".to_owned());
            Ok(RequestFacts::scoped("principal-a"))
        }
    });
    endpoint.build().unwrap()
}

async fn with_key(endpoint: &Endpoint) -> Answered {
    let mut request = request(user("Hello").to_string());
    let key = "secret-key".parse().unwrap();
    request.headers_mut().insert("x-api-key", key);
    send_raw(endpoint, request).await
}

#[tokio::test]
async fn test_endpoint_with_dependencies_blocks_unauthorized() {
    let answer = send(&protected(&Arc::default()), &user("Hello")).await;
    assert_eq!(answer.status, 401);
    assert_eq!(answer.json()["detail"], "Unauthorized");
}

#[tokio::test]
async fn test_endpoint_with_dependencies_allows_authorized() {
    let answer = with_key(&protected(&Arc::default())).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
}

#[tokio::test]
async fn test_endpoint_without_dependencies_is_accessible() {
    let endpoint = Endpoint::builder(simple()).single_user().build().unwrap();
    let answer = send(&endpoint, &user("Hello")).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
}

fn refused(result: Result<Endpoint>, text: &str) {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_endpoint_requires_explicit_authorization_mode() {
    refused(
        Endpoint::builder(simple()).build(),
        "authorization must be explicit",
    );
}

#[test]
fn test_endpoint_snapshot_store_requires_explicit_authorization_mode() {
    let agent = keeping(MemorySnapshots::new());
    refused(
        Endpoint::builder(agent).build(),
        "authorization must be explicit",
    );
}

#[test]
fn test_endpoint_wrapped_snapshot_store_requires_explicit_authorization_mode() {
    let options = AgUiOptions::new().snapshots(Arc::new(MemorySnapshots::new()));
    let agent = AgUiAgent::with_options(Stub::new(&json!([])), options);
    refused(
        Endpoint::builder(agent).build(),
        "authorization must be explicit",
    );
}

#[test]
fn test_endpoint_rejects_conflicting_authorization_modes() {
    let both = open_to(simple(), "tenant-a").single_user();
    refused(both.build(), "exactly one AG-UI authorization mode");
}

#[tokio::test]
async fn test_endpoint_authorization_scope_resolver_uses_fastapi_dependencies() {
    let seen = Arc::default();
    let endpoint = protected(&seen);
    assert_eq!(send(&endpoint, &user("Hello")).await.status, 401);
    assert_eq!(with_key(&endpoint).await.status, 200);
    assert_eq!(*seen.lock().unwrap(), ["principal-a"]);
}

#[tokio::test]
async fn test_endpoint_authorization_scope_resolver_awaits_sync_dependency_result() {
    let endpoint = Endpoint::builder(simple()).scope(|_| {
        let later = tokio::spawn(async { "tenant-a" });
        async move { Ok(RequestFacts::scoped(later.await.unwrap())) }
    });
    assert_eq!(
        send(&endpoint.build().unwrap(), &user("Hello"))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn test_endpoint_invalid_authorization_scope_fails_before_runner() {
    let stub = Stub::new(&updates(&[said("Hi")]));
    let endpoint = open_to(AgUiAgent::new(stub.clone()), "").build().unwrap();
    let answer = send(&endpoint, &user("Hello")).await;
    assert_eq!(answer.status, 500);
    assert_eq!(
        answer.json(),
        json!({"detail": "An internal error has occurred."})
    );
    assert!(stub.requests().is_empty());
}

#[tokio::test]
async fn test_endpoint_accepts_snapshot_store_with_scope_resolver() {
    let endpoint = open_to(keeping(MemorySnapshots::new()), "tenant-a")
        .build()
        .unwrap();
    let answer = send(&endpoint, &user_in("thread-1", "Hello")).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
}

/// Remembers each key.
#[derive(Clone, Default)]
struct Recording {
    store: Arc<MemorySnapshots>,
    keys: Arc<Mutex<Vec<String>>>,
}

impl Recording {
    fn seen(&self, key: &ThreadKey) {
        self.keys.lock().unwrap().push(key.scope().to_owned());
    }
}

impl SnapshotStore for Recording {
    fn save<'a>(
        &'a self,
        key: &'a ThreadKey,
        snapshot: ThreadSnapshot,
    ) -> BoxFuture<'a, Result<()>> {
        self.seen(key);
        self.store.save(key, snapshot)
    }

    fn load<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<Option<ThreadSnapshot>>> {
        self.seen(key);
        self.store.load(key)
    }

    fn delete<'a>(&'a self, key: &'a ThreadKey) -> BoxFuture<'a, Result<bool>> {
        self.seen(key);
        self.store.delete(key)
    }

    fn clear<'a>(&'a self, scope: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        self.store.clear(scope)
    }
}

#[tokio::test]
async fn test_endpoint_accepts_snapshot_store_in_single_user_mode() {
    let store = Recording::default();
    let single = || {
        Endpoint::builder(keeping(store.clone()))
            .single_user()
            .build()
            .unwrap()
    };
    let (one, other) = (single(), single());
    let mut scopes = Vec::new();
    for endpoint in [&one, &other, &one] {
        sound(&ask_endpoint(endpoint, &user_in("shared-thread", "Hello")).await);
        let keys = std::mem::take(&mut *store.keys.lock().unwrap());
        assert!(keys.iter().all(|key| *key == keys[0]));
        scopes.push(keys[0].clone());
    }
    assert_ne!(scopes[0], scopes[1]);
    assert_eq!(scopes[0], scopes[2]);
}

/// The types of Rust leave three wrong answers: no scope, an empty scope, and a refusal because of a failure.
#[tokio::test]
async fn test_endpoint_invalid_snapshot_scope_has_no_protected_side_effects() {
    type Wrong = fn() -> Result<RequestFacts, Refusal>;
    let wrong: [Wrong; 4] = [
        || Ok(RequestFacts::new()),
        || Ok(RequestFacts::scoped("")),
        || Ok(RequestFacts::scoped("tenant-a").approval_scope("")),
        || {
            Err(Refusal::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "An internal error has occurred.",
            ))
        },
    ];
    let resume = json!([{"interruptId": "pending-protected-tool", "status": "resolved", "payload": {"approved": true}}]);
    for resolve in wrong {
        for (messages, resume) in [
            (
                json!([{"role": "user", "content": "Run protected_tool"}]),
                Value::Null,
            ),
            (json!([]), Value::Null),
            (json!([]), resume.clone()),
        ] {
            let client = FakeClient::new([says("must not run")]);
            let effect: Tool = tool("protected_tool", &[], |_| "must not execute".to_owned());
            let store = Recording::default();
            let options = AgUiOptions::new().snapshots(store.clone());
            let agent = screen_with(&client, effect.clone(), options);
            let endpoint = Endpoint::builder(agent).scope(move |_| async move { resolve() });
            let endpoint = endpoint.keepalive(None).build().unwrap();
            let scope =
                json!({"__ag_ui_snapshot_scope": "tenant-a", "__ag_ui_approval_scope": "tenant-a"});
            let input = json!({
                "threadId": "retained-thread",
                "runId": "invalid-scope-run",
                "messages": messages,
                "resume": resume,
                "state": scope,
                "forwardedProps": scope,
            });
            let answer = send(&endpoint, &input).await;
            assert_eq!(answer.status, 500);
            assert_eq!(
                answer.json(),
                json!({"detail": "An internal error has occurred."})
            );
            assert!(client.requests().is_empty());
            assert_eq!(effect.call_count(), 0);
            assert!(store.keys.lock().unwrap().is_empty());
        }
    }
}
