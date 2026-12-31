//! `TestableAIProjectClientTests.cs`: the requests to a memory store.

use agent_framework_core::Session;
use agent_framework_core::types::Message;
use agent_framework_transport::TransportRequest;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::memories::{Store, after, before, found, state};
use crate::requests::run;

fn missing() -> (StatusCode, Value) {
    let error = json!({"error": {"code": "not_found", "message": "no such store"}});
    (StatusCode::NOT_FOUND, error)
}

fn ok() -> (StatusCode, Value) {
    (StatusCode::OK, json!({"name": "test_store"}))
}

fn is(request: &TransportRequest, method: &Method, path: &str) {
    assert_eq!(request.method, method);
    assert_eq!(request.path, format!("memory_stores{path}?api-version=v1"));
    assert_eq!(
        request.headers["foundry-features"],
        "MemoryStores=V1Preview"
    );
}

#[test]
fn update_memories_async_matches_sdk_request_async() {
    let answer = json!({"update_id": "test-update-id", "status": "queued"});
    let store = Store::with([(StatusCode::ACCEPTED, answer)]);
    let session = Session::new();
    let input = vec![Message::user("I prefer concise answers.")];
    after(&store.memory(), &session, input, Vec::new());
    is(
        &store.requests()[0],
        &Method::POST,
        "/test_store:update_memories",
    );
    let item = json!({"type": "message", "role": "user", "content": "I prefer concise answers."});
    assert_eq!(
        store.bodies("update_memories")[0],
        json!({"scope": "user_123", "items": [item], "update_delay": 300})
    );
    assert_eq!(state(&session)["previous_update_id"], "test-update-id");
}

#[test]
fn delete_scope_async_matches_sdk_request_async() {
    for answer in [ok(), missing()] {
        let general = (StatusCode::OK, found("s1", &["Lives in Bern."]));
        let store = Store::with([general, answer]);
        let memory = store.memory();
        let session = Session::new();
        before(&memory, &session, Vec::new());
        run(memory.delete_memories(&session)).unwrap();
        let request = &store.requests()[1];
        is(request, &Method::POST, "/test_store:delete_scope");
        assert_eq!(store.bodies("delete_scope"), [json!({"scope": "user_123"})]);
        assert_eq!(state(&session), Value::Null);
    }
    let error = run(Store::broken().memory().delete_memories(&Session::new()));
    error.unwrap_err();
}

#[test]
fn create_memory_store_async_matches_sdk_request_async() {
    let store = Store::with([missing(), ok()]);
    let made = store.memory();
    let made = made.ensure_store("chat-model", "embedding-model", Some("Notes"));
    assert!(run(made).unwrap());
    let requests = store.requests();
    is(&requests[0], &Method::GET, "/test_store");
    is(&requests[1], &Method::POST, "");
    let body: Value = serde_json::from_slice(&requests[1].body).unwrap();
    let definition = json!({
        "kind": "default",
        "chat_model": "chat-model",
        "embedding_model": "embedding-model",
    });
    let expected = json!({"name": "test_store", "definition": definition, "description": "Notes"});
    assert_eq!(body, expected);
}

#[test]
fn get_memory_store_async_matches_sdk_request_async() {
    let store = Store::with([ok()]);
    let memory = store.memory();
    assert!(!run(memory.ensure_store("chat", "embedding", None)).unwrap());
    let requests = store.requests();
    assert_eq!(requests.len(), 1);
    is(&requests[0], &Method::GET, "/test_store");
}
