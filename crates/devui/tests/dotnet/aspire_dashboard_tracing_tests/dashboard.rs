//! The questions to the dashboard.

use agent_framework_core::Secret;
use agent_framework_devui::Dashboard;
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::StatusCode;
use serde_json::{Value, json};

const TRACE: &str = "00112233445566778899aabbccddeeff";

fn key() -> Secret {
    Secret::from("dashboard-secret")
}

/// Asks for one trace. The dashboard gives this answer.
async fn asked(key: Option<Secret>, reply: HttpReply) -> (Option<Vec<Value>>, FakeTransport) {
    let service = FakeTransport::new().reply(reply);
    let dashboard = Dashboard::with_transport(service.clone(), key);
    let events = dashboard.events(TRACE, "resp_123", "writer-service/writer");
    (events.await, service)
}

#[tokio::test]
async fn get_trace_events_async_uses_trace_by_id_endpoint_and_keeps_dashboard_key_server_side_async()
 {
    let span = json!({ "traceId": TRACE, "spanId": "0011223344556677", "name": "invoke_agent" });
    let answer = json!({
        "data": { "resourceSpans": [{ "scopeSpans": [{ "spans": [span] }] }] },
        "totalCount": 1,
        "returnedCount": 1,
    });
    let (events, service) = asked(Some(key()), HttpReply::json(&answer)).await;
    assert_eq!(events.unwrap().len(), 1);
    let sent = service.sent().remove(0);
    assert_eq!(sent.path, format!("api/telemetry/traces/{TRACE}"));
    assert_eq!(sent.headers["x-api-key"], "dashboard-secret");
    assert!(sent.headers["x-api-key"].is_sensitive());
}

#[tokio::test]
async fn get_trace_events_async_truncated_trace_response_returns_unavailable_async() {
    let part = json!({ "data": { "resourceSpans": [] }, "totalCount": 2, "returnedCount": 1 });
    assert_eq!(asked(Some(key()), HttpReply::json(&part)).await.0, None);
}

#[tokio::test]
async fn get_trace_events_async_empty_dashboard_payload_returns_no_events_async() {
    let empty = json!({ "totalCount": 0, "returnedCount": 0, "data": null });
    let (events, service) = asked(None, HttpReply::json(&empty)).await;
    assert_eq!(events, Some(Vec::new()));
    assert!(!service.sent()[0].headers.contains_key("x-api-key"));
}

#[tokio::test]
async fn get_trace_events_async_dashboard_failure_returns_unavailable_without_throwing_async() {
    let failure = HttpReply::status(StatusCode::SERVICE_UNAVAILABLE, "");
    assert_eq!(asked(Some(key()), failure).await.0, None);
}

/// The key must not leave the own computer.
#[test]
fn try_resolve_dashboard_connection_non_loopback_url_does_not_expose_api_key() {
    let error = Dashboard::new("https://example.com:16500", Some(key())).unwrap_err();
    assert!(!format!("{error:?}").contains("dashboard-secret"));
    let near = Dashboard::new("https://localhost:16500", Some(key())).unwrap();
    assert!(!format!("{near:?}").contains("dashboard-secret"));
}
