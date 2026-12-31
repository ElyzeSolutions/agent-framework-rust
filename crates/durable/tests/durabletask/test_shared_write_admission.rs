//! Which saved states a turn may change. An old or a broken state stays as it is, and no agent runs for it.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::{SavedState, SessionState};
use serde_json::{Value, json};

use crate::history::answer;
use crate::host::{Host, Plain};
use crate::state::{empty, finished, map, read, refused};

const LEGACY: [&str; 3] = ["1.0.0", "1.1.0", "1.2.0"];

fn shared() -> [Value; 4] {
    [
        empty("2.0.0"),
        finished("succeeded", false, false),
        finished("failed", false, false),
        finished("succeeded", false, true),
    ]
}

fn talk() -> Value {
    json!([
        {
            "$type": "request", "correlationId": "previous", "createdAt": "2026-09-16T10:00:00Z",
            "messages": [{"role": "user", "contents": [{"$type": "text", "text": "previous question"}]}],
        },
        {
            "$type": "response", "correlationId": "previous", "createdAt": "2026-09-16T10:01:00Z",
            "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "previous answer"}]}],
        },
    ])
}

fn legacy(version: &str, has_talk: bool) -> Value {
    let mut raw = empty(version);
    if has_talk {
        raw["data"]["conversationHistory"] = talk();
    }
    raw
}

/// States that no program wrote.
fn broken() -> Vec<Value> {
    let mut broken = vec![
        json!(false),
        json!(0),
        json!([]),
        json!([{"data": {}}]),
        json!(""),
        json!({"data": {"conversationHistory": []}}),
        json!({"schemaVersion": "2.0.0", "data": {}}),
        json!({"schemaVersion": "3.0.0", "data": {}}),
    ];
    for version in ["1.1.0", "2.0.0"] {
        broken.push(json!({"schemaVersion": version}));
        for data in [json!(null), json!(false), json!([]), json!("invalid")] {
            broken.push(json!({"schemaVersion": version, "data": data}));
        }
    }
    broken
}

/// All operations that write. None of them may touch the state, and the agent must not run.
async fn refuses_all(raw: &Value) {
    let agent = Plain::say("must not run");
    let mut host = Host::new(agent.durable()).with_state(raw);
    let before = host.saved.clone();
    let requests = [
        json!({"message": "question", "correlationId": "new"}),
        json!({"message": "question", "correlationId": "c"}),
        json!({"message": "question"}),
        json!("{not json"),
    ];
    for request in requests {
        host.refuse(request).await;
    }
    host.call("reset", None).await.unwrap_err();
    assert_eq!(host.saved, before, "{raw}");
    assert_eq!(host.writes, 0, "{raw}");
    assert_eq!(agent.requests.lock().unwrap().len(), 0, "{raw}");
}

#[test]
fn test_explicit_legacy_state_accepts_exact_legacy_versions() {
    for version in LEGACY {
        for has_talk in [false, true] {
            let raw = legacy(version, has_talk);
            let state = SavedState::from_json(raw.clone()).unwrap();
            assert_eq!(state.schema_version(), version);
            assert_eq!(state.json(), &map(raw));
            let SavedState::Legacy(state) = state else {
                panic!("{version} is an old version");
            };
            assert_eq!(state.message_count(), if has_talk { 2 } else { 0 });
        }
    }
}

#[test]
fn test_explicit_legacy_state_rejects_shared_future_and_invalid_versions() {
    let versions = [
        json!(null),
        json!(false),
        json!(0),
        json!(2),
        json!([]),
        json!({}),
        json!(""),
        json!("1"),
        json!("1.1"),
        json!("1.0.1"),
        json!("1.1.1"),
        json!("1.2.1"),
        json!("1.3.0"),
        json!("01.1.0"),
        json!("1.1.0 "),
        json!("v1.1.0"),
        json!("1.1.0-preview"),
        json!("1.1.0+build"),
        json!("2.0.1"),
        json!("3.0.0"),
    ];
    for version in versions {
        let raw = json!({"schemaVersion": version, "data": {"conversationHistory": []}});
        assert!(refused(&raw).contains("schemaVersion"), "{version}");
    }
}

#[test]
fn test_explicit_legacy_loader_rejects_malformed_existing_state() {
    for raw in broken() {
        SavedState::from_json(raw).unwrap_err();
    }
}

#[test]
fn test_public_mutable_state_defaults_to_canonical_v2() {
    assert_eq!(SessionState::new().json(), &map(empty("2.0.0")));
    assert_eq!(SessionState::default(), SessionState::new());
}

#[test]
fn test_public_mutable_loader_preserves_every_canonical_v2_shape() {
    for raw in shared() {
        assert_eq!(read(&raw).into_json(), map(raw));
    }
}

#[tokio::test]
async fn test_run_rejects_legacy_before_parsing_execution_callbacks_or_error_recording() {
    for version in LEGACY {
        for has_talk in [false, true] {
            refuses_all(&legacy(version, has_talk)).await;
        }
    }
}

#[tokio::test]
async fn test_malformed_backing_is_never_treated_as_fresh_or_overwritten() {
    for raw in broken() {
        refuses_all(&raw).await;
    }
}

#[test]
fn test_v2_writes_cannot_discard_committed_completions() {
    for raw in shared().into_iter().skip(1) {
        let old = read(&raw);
        let new = SessionState::new();
        new.check_follows(&old, crate::state::noon()).unwrap_err();
        old.check_follows(&old, crate::state::noon()).unwrap();
    }
}

#[tokio::test]
async fn test_v2_default_writes_success_and_failure_with_canonical_delivery() {
    for has_state in [false, true] {
        for is_failure in [false, true] {
            let end = if is_failure {
                Err(Error::new(ErrorKind::Agent, "offline model failure"))
            } else {
                Ok(answer("writer response"))
            };
            let mut raw = empty("2.0.0");
            if has_state {
                raw = finished("succeeded", false, false);
                raw["data"]["conversationHistory"] = talk();
            }
            let mut host = Host::new(Plain::new([end]).durable()).with_state(&raw);
            let response = host.say("question", "new").await;
            assert_eq!(host.writes, 1);
            let status = response.additional_properties.get("durable_status");
            assert_eq!(status, is_failure.then_some(&json!("error")));

            let saved = host.raw();
            read(&saved);
            let history = saved["data"]["conversationHistory"].as_array().unwrap();
            let (old, new) = history.split_at(if has_state { 2 } else { 0 });
            let kinds: Vec<_> = new.iter().map(|entry| entry["$type"].clone()).collect();
            if is_failure {
                assert_eq!(kinds, ["request"]);
            } else {
                assert_eq!(kinds, ["request", "response"]);
                assert_eq!(response.text(), "writer response");
            }
            assert!(new.iter().all(|entry| entry["correlationId"] == "new"));

            let outcome = if is_failure { "failed" } else { "succeeded" };
            let result = &saved["data"]["terminalResults"]["new"];
            let receipt = &saved["data"]["completionReceipts"]["new"];
            for record in [result, receipt] {
                assert_eq!(record["correlationId"], "new");
                assert_eq!(record["outcome"], outcome);
            }
            assert_eq!(receipt["completedAt"], result["completedAt"]);
            assert_eq!(receipt["resultExpiresAt"], result["resultExpiresAt"]);
            assert_eq!(receipt["resultState"], "available");
            if is_failure {
                assert_eq!(result["error"]["code"], "Agent");
                assert_eq!(result["error"]["message"], "offline model failure");
                let content = &result["response"]["messages"][0]["contents"][0];
                assert_eq!(content["$type"], "error");
            }
            if has_state {
                assert_eq!(json!(old), talk());
                for field in ["terminalResults", "completionReceipts"] {
                    assert_eq!(saved["data"][field]["c"], raw["data"][field]["c"]);
                }
            }
        }
    }
}

#[tokio::test]
async fn test_v2_reset_uses_real_host_dispatch_and_preserves_committed_delivery() {
    for expected in shared() {
        let mut raw = expected.clone();
        raw["data"]["conversationHistory"] = talk();
        raw["data"]["session"] =
            json!({"session_id": "test-session", "state": {"before_reset": true}});
        let agent = Plain::say("must not run");
        let mut host = Host::new(agent.durable()).with_state(&raw);
        host.reset().await;
        assert_eq!(host.writes, 1);
        assert_eq!(host.raw(), expected);
        assert_eq!(agent.requests.lock().unwrap().len(), 0);
    }
}
