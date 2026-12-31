//! From the request of the screen to the spans of the dashboard.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::Secret;
use agent_framework_devui::{Backend, Dashboard, Gather};
use agent_framework_testkit::{FakeTransport, HttpReply};
use futures_util::future::join_all;
use http::StatusCode;
use serde_json::{Value, json};

use crate::front::{AgentServer, Front};

const TRACES: &str = "api/telemetry/traces/";

/// A dashboard that knows each trace.
pub fn full() -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::decide(|request| {
        let Some(trace) = request.path.strip_prefix(TRACES) else {
            return HttpReply::json(&json!([]));
        };
        let span =
            json!({ "traceId": trace, "spanId": "0011223344556677", "name": "invoke_agent" });
        HttpReply::json(&json!({
            "data": { "resourceSpans": [{ "scopeSpans": [{ "spans": [span] }] }] },
            "totalCount": 1,
            "returnedCount": 1,
        }))
    }))
}

/// The screen in front of the agent server `writer-service`.
pub fn front(agents: &AgentServer, dashboard: &FakeTransport) -> Front {
    let backend = Backend::with_transport("writer-service", agents.clone()).unwrap();
    let key = Some(Secret::from("dashboard-secret"));
    let dashboard = Dashboard::with_transport(dashboard.clone(), key);
    Front::new(Gather::new().backend(backend).dashboard(dashboard))
}

pub fn order(response_id: &str, stream: bool) -> Value {
    let metadata = json!({ "entity_id": "writer-service/writer", "test_response_id": response_id });
    json!({ "metadata": metadata, "input": "hello", "stream": stream })
}

pub fn traces(response_id: &str) -> String {
    format!("/v1/responses/{response_id}/traces")
}

/// The traces for which somebody asked the dashboard.
fn asked(dashboard: &FakeTransport) -> Vec<String> {
    let sent = dashboard.sent();
    let ids = sent.iter().filter_map(|one| one.path.strip_prefix(TRACES));
    ids.map(str::to_owned).collect()
}

async fn has_traces(front: &Front) -> bool {
    let meta = front.get("/meta").await.json();
    meta["capabilities"]["trace_retrieval"].as_bool().unwrap()
}

#[tokio::test]
async fn aggregator_response_trace_flow_propagates_trace_and_returns_dashboard_spans_async() {
    let (agents, dashboard) = (AgentServer::default(), full());
    let front = front(&agents, &dashboard);
    assert!(has_traces(&front).await);
    let reply = front.post("/v1/responses", &order("resp_1", true)).await;
    assert!(reply.text.contains("resp_1"));
    let parent = agents.sent()[0].headers["traceparent"].clone();
    let parts: Vec<&str> = parent.to_str().unwrap().split('-').collect();
    let lengths: Vec<usize> = parts.iter().map(|part| part.len()).collect();
    assert_eq!(lengths, [2, 32, 16, 2]);
    assert_eq!((parts[0], parts[3]), ("00", "01"));
    let events = front.get(&traces("resp_1")).await.json();
    assert_eq!(events["data"][0]["type"], "response.trace.completed");
    let data = &events["data"][0]["data"];
    assert_eq!(data["trace_id"], parts[1]);
    assert_eq!(data["entity_id"], "writer-service/writer");
    for request in dashboard.sent() {
        assert_eq!(request.headers["x-api-key"], "dashboard-secret");
    }
}

#[tokio::test]
async fn aggregator_response_before_meta_still_propagates_trace_async() {
    let (agents, dashboard) = (AgentServer::default(), full());
    let front = front(&agents, &dashboard);
    front.post("/v1/responses", &order("resp_1", true)).await;
    assert_eq!(front.get(&traces("resp_1")).await.status, 200);
    assert_eq!(asked(&dashboard), [agents.trace_id("resp_1")]);
    assert_eq!(dashboard.sent().len(), 1);
}

#[tokio::test]
async fn aggregator_dashboard_indexing_returns_accepted_until_trace_is_available_async() {
    let agents = AgentServer::default();
    let dashboard = full().reply(HttpReply::status(StatusCode::NOT_FOUND, ""));
    let front = front(&agents, &dashboard);
    front.post("/v1/responses", &order("resp_1", true)).await;
    let pending = front.get(&traces("resp_1")).await;
    assert_eq!(pending.status, 202);
    assert_eq!(pending.json()["data"], json!([]));
    let ready = front.get(&traces("resp_1")).await;
    assert_eq!(ready.status, 200);
    assert_eq!(ready.json()["data"][0]["data"]["response_id"], "resp_1");
    let trace = agents.trace_id("resp_1");
    assert_eq!(asked(&dashboard), [trace.clone(), trace]);
}

#[tokio::test]
async fn aggregator_meta_probe_success_is_latched_async() {
    let works = Arc::new(AtomicBool::new(false));
    let state = Arc::clone(&works);
    let dashboard = FakeTransport::new().otherwise(HttpReply::decide(move |_| {
        let status = if state.load(Ordering::SeqCst) {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        HttpReply::status(status, "[]")
    }));
    let front = front(&AgentServer::default(), &dashboard);
    assert!(!has_traces(&front).await);
    works.store(true, Ordering::SeqCst);
    assert!(has_traces(&front).await);
    works.store(false, Ordering::SeqCst);
    assert!(has_traces(&front).await);
    assert_eq!(dashboard.sent().len(), 2);
}

#[tokio::test]
async fn aggregator_non_streaming_response_captures_response_id_and_returns_traces_async() {
    let (agents, dashboard) = (AgentServer::default(), full());
    let front = front(&agents, &dashboard);
    let reply = front.post("/v1/responses", &order("resp_1", false)).await;
    assert_eq!(reply.json()["id"], "resp_1");
    assert_eq!(front.get(&traces("resp_1")).await.status, 200);
    assert_eq!(asked(&dashboard), [agents.trace_id("resp_1")]);
}

/// A short answer would hide the id of the response.
#[tokio::test]
async fn aggregator_response_capture_requests_identity_encoding_async() {
    for stream in [true, false] {
        for encoding in ["gzip", "br"] {
            let agents = AgentServer::default();
            let front = front(&agents, &full());
            let asked = crate::site::request("POST", "/v1/responses")
                .header("content-type", "application/json")
                .header("accept-encoding", encoding);
            let body = order("resp_1", stream).to_string();
            let reply = front.send(asked.body(body.into()).unwrap()).await;
            assert!(reply.text.contains("resp_1"));
            assert_eq!(reply.header("content-encoding"), None);
            assert_eq!(agents.sent()[0].headers["accept-encoding"], "identity");
            assert_eq!(front.get(&traces("resp_1")).await.status, 200);
        }
    }
}

/// The clock of the test goes on by itself, so the two seconds of the limit need no time.
#[tokio::test(start_paused = true)]
async fn aggregator_dashboard_trace_timeout_returns_service_unavailable_async() {
    let dashboard = FakeTransport::new().otherwise(HttpReply::Silent);
    let front = front(&AgentServer::default(), &dashboard);
    assert!(!has_traces(&front).await);
    let reply = front.post("/v1/responses", &order("resp_1", true)).await;
    assert_eq!(reply.status, 200);
    assert_eq!(front.get(&traces("resp_1")).await.status, 503);
}

#[tokio::test]
async fn aggregator_dashboard_unavailable_does_not_break_agent_response_async() {
    let down = HttpReply::status(StatusCode::SERVICE_UNAVAILABLE, "");
    let dashboard = FakeTransport::new().otherwise(down);
    let front = front(&AgentServer::default(), &dashboard);
    let reply = front.post("/v1/responses", &order("resp_1", true)).await;
    assert_eq!(reply.status, 200);
    assert!(reply.text.contains("resp_1"));
    assert_eq!(front.get(&traces("resp_1")).await.status, 503);
}

#[tokio::test]
async fn aggregator_concurrent_responses_do_not_cross_wire_trace_ids_async() {
    let agents = AgentServer::default();
    let front = front(&agents, &full());
    let ids: Vec<String> = (0..12).map(|index| format!("resp_{index}")).collect();
    let runs = ids.iter().map(|id| {
        let order = order(id, true);
        let front = &front;
        async move { front.post("/v1/responses", &order).await.status }
    });
    assert!(join_all(runs).await.iter().all(|status| *status == 200));
    let mut all = std::collections::BTreeSet::new();
    for id in &ids {
        let events = front.get(&traces(id)).await.json();
        let data = &events["data"][0]["data"];
        assert_eq!(data["response_id"], json!(id));
        assert_eq!(data["trace_id"], json!(agents.trace_id(id)));
        all.insert(data["trace_id"].to_string());
    }
    assert_eq!(all.len(), ids.len());
}

#[tokio::test]
async fn aggregator_trace_mapping_capacity_evicts_older_responses_async() {
    let agents = AgentServer::default();
    let front = front(&agents, &full());
    front.post("/v1/responses", &order("resp_0", false)).await;
    assert_eq!(front.get(&traces("resp_0")).await.status, 200);
    for index in 1..=512 {
        let order = order(&format!("resp_{index}"), false);
        front.post("/v1/responses", &order).await.json();
    }
    assert_eq!(front.get(&traces("resp_0")).await.status, 404);
    assert_eq!(front.get(&traces("resp_512")).await.status, 200);
}
