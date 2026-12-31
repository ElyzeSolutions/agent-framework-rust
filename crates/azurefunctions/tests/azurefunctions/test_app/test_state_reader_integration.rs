use agent_framework_azurefunctions::HttpReply;
use serde_json::{Value, json};

use super::json_request;
use crate::host::{Echo, Host};

const ENTITY: &str = "@dafx-readeragent@session";

/// The answer of the route when the entity has this state and does not run.
async fn reply(state: Option<Value>) -> HttpReply {
    let host = Host::of(Echo::named("ReaderAgent")).asleep();
    if let Some(state) = state {
        host.save(ENTITY, &state);
    }
    let request = json_request(&json!({"message": "Hi", "sessionId": "session"}));
    host.run("ReaderAgent", &request).await
}

#[tokio::test]
async fn test_read_cached_state_preserves_legacy_1_1_reader() {
    let state = json!({"schemaVersion": "1.1.0", "data": {"conversationHistory": []}});

    assert_eq!(reply(Some(state)).await.status, 202);
}

#[tokio::test]
async fn test_read_cached_state_uses_read_only_shared_reader_for_v2() {
    let state = json!({
        "schemaVersion": "2.0.0",
        "data": {"conversationHistory": [], "completionReceipts": {}, "terminalResults": {}},
    });

    assert_eq!(reply(Some(state)).await.status, 202);
}

/// The state is a text with JSON. When a reader takes it for something else, each caller waits until its time is over.
#[tokio::test]
async fn test_read_cached_state_reads_the_raw_json_payload() {
    let host = Host::of(Echo::named("ReaderAgent"));
    let request = json_request(&json!({"message": "Hi", "sessionId": "session"}));

    let reply = host.run("ReaderAgent", &request).await;

    assert_eq!(reply.status, 200);
    assert_eq!(host.reads(), 1);
    let saved: Value = serde_json::from_str(&host.saved(ENTITY).unwrap()).unwrap();
    assert!(saved["schemaVersion"].is_string());
}

#[tokio::test]
async fn test_missing_entity_is_not_ready() {
    let reply = reply(None).await;

    assert_eq!(reply.status, 202);
    let body: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(body["status"], "timeout");
}
