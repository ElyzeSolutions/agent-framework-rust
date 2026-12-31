//! The scheduler finds each run of its hub by the id. The routes give only the runs of their own workflow.

use agent_framework_durable::backend::RunPhase;

use crate::stage::{Stage, echoing, respond, stage, state, status};

/// The status of the answers of both routes for a run with this name. Nothing of a foreign run goes out, and nothing goes in.
async fn codes(host: &Stage) -> (u16, u16) {
    let shown = host.status("orders", &status("orders", "run-1")).await;
    let request = respond("orders", "run-1", "question", "true");
    let sent = host.respond("orders", &request).await;
    if shown.status != 200 {
        assert_eq!(shown.body, r#"{"error":"Instance not found"}"#);
        assert_eq!(sent.body, shown.body);
        assert_eq!(host.log().raised.len(), 0);
    }
    (shown.status.as_u16(), sent.status.as_u16())
}

async fn codes_of(name: &str) -> (u16, u16) {
    let host = stage(echoing("orders"));
    host.show([state("run-1", name, RunPhase::Running)]);
    codes(&host).await
}

#[tokio::test]
async fn test_accepts_matching_workflow_orchestration() {
    for name in ["dafx-orders", "DAFX-ORDERS", "DAFX-orders"] {
        assert_eq!(codes_of(name).await, (200, 200));
    }
}

#[tokio::test]
async fn test_rejects_none_status() {
    assert_eq!(codes(&stage(echoing("orders"))).await, (404, 404));
}

#[tokio::test]
async fn test_rejects_status_without_name() {
    assert_eq!(codes_of("").await, (404, 404));
}

#[tokio::test]
async fn test_rejects_other_orchestration_name() {
    for name in [
        "SomeUserOrchestration",
        "dafx-WeatherAgent",
        "dafx-billing",
        "workflow_orchestrator",
    ] {
        assert_eq!(codes_of(name).await, (404, 404), "{name}");
    }
}
