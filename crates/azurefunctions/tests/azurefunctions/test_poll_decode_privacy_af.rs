use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::host::{CORRELATION, Read};
use crate::reader::{COMPLETED_AT, Reader, request, shared_state, wire_response};

const PRIVATE: &str = "PRIVATE-STORED-PAYLOAD";
const READ_ERROR: &str = "Failed to read the stored agent response.";

fn good() -> Read {
    Read::State(shared_state("succeeded", wire_response("Recovered")))
}

fn unreadable(created_at: &Value) -> Value {
    let entry = json!({"$type": PRIVATE, "createdAt": created_at, "messages": []});
    json!({"schemaVersion": "1.1.0", "data": {"conversationHistory": [entry]}})
}

/// All three ways to ask end at once with this error. Nobody sees a part of the state.
async fn check_private_end(state: Value, code: &str, text: &str) {
    let logs = Logs::start();
    let reader = || Reader::new([Read::State(state.clone()), good()]);

    let (json, plain, tool) = (reader(), reader(), reader());
    let (status, body) = json.json().await;
    assert_eq!(status, 500);
    assert_eq!(body["status"], "error");
    assert_eq!(body["errorCode"], code);
    assert_eq!(body["error"], text);
    assert_eq!(body["response"], Value::Null);
    let reply = plain.text().await;
    assert_eq!((reply.status.as_u16(), reply.body.as_str()), (500, text));
    let error = tool.tool().await.unwrap_err().to_string();
    assert!(
        error.contains(&format!("Agent execution failed: {text}")),
        "{error}"
    );

    for reader in [json, plain, tool] {
        assert_eq!(reader.0.reads(), 1);
    }
    let seen = format!("{body}{}{error}{}", reply.body, logs.texts().join("\n"));
    assert!(!seen.contains(PRIVATE), "{seen}");
}

#[tokio::test]
async fn test_decode_failure_is_constant_private_and_terminal() {
    for created_at in [json!(COMPLETED_AT), json!({"private": PRIVATE})] {
        check_private_end(unreadable(&created_at), "state_read_error", READ_ERROR).await;
    }
}

#[tokio::test]
async fn test_http_alias_warnings_never_include_private_session_or_stored_values() {
    let session = format!("{PRIVATE}-session");
    for is_text in [false, true] {
        for name in ["sessionId", "session_id"] {
            let logs = Logs::start();
            let reader = Reader::of(unreadable(&json!(COMPLETED_AT)));
            let mut request = request(is_text);
            request.query.clear();
            if !is_text {
                request.body = json!({"message": "question"}).to_string().into();
            }
            let request = request.with_query(name, session.as_str());

            let reply = reader.send(request).await;

            assert_eq!(reply.status, 500);
            assert!(reply.body.contains(READ_ERROR), "{}", reply.body);
            assert_eq!(reader.0.signal().entity.key(), session);
            let warnings = logs.warnings();
            let old = warnings
                .iter()
                .filter(|line| line.contains("Deprecated agent HTTP field names were used"))
                .count();
            assert_eq!(old, usize::from(name == "session_id"));
            assert!(!logs.texts().join("\n").contains(PRIVATE));
        }
    }
}

#[tokio::test]
async fn test_transport_read_failure_still_retries() {
    let reader = || Reader::new([Read::Offline, good()]);

    let (json, plain, tool) = (reader(), reader(), reader());
    let (status, body) = json.json().await;
    assert_eq!((status, &body["response"]), (200, &json!("Recovered")));
    assert_eq!(plain.text().await.body, "Recovered");
    assert_eq!(tool.tool().await.unwrap(), "Recovered");

    for reader in [json, plain, tool] {
        assert_eq!(reader.0.reads(), 2);
        assert_eq!(reader.0.signals().len(), 1);
    }
}

#[tokio::test]
async fn test_provider_failure_diagnostic_is_not_replaced() {
    let text = "Approved provider diagnostic.";
    let mut state = shared_state("failed", wire_response("Recovered"));
    state["data"]["terminalResults"][CORRELATION]["error"] =
        json!({"code": "provider_failure", "message": text});
    let reader = || Reader::of(state.clone());

    let (status, body) = reader().json().await;
    assert_eq!(status, 500);
    assert_eq!(body["errorCode"], "provider_failure");
    assert_eq!(body["error"], text);
    assert_eq!(reader().text().await.body, text);
    let error = reader().tool().await.unwrap_err().to_string();
    assert!(
        error.contains(&format!("Agent execution failed: {text}")),
        "{error}"
    );
}

#[tokio::test]
async fn test_targeted_profile_failure_is_a_private_terminal_projection_error() {
    let mut state = shared_state("succeeded", wire_response("Recovered"));
    state["data"]["terminalResults"][CORRELATION]["response"]["pythonCoreFields"] = json!({
        "profile": "agent-framework-python.core-fields", "version": 1, "fields": PRIVATE,
    });

    check_private_end(
        state,
        "response_projection_error",
        "Failed to project the stored agent response.",
    )
    .await;
}
