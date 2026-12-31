//! The status and the answer to a question are always JSON, also for a caller that wants a text.

use agent_framework_azurefunctions::HttpRequest;
use agent_framework_durable::backend::RunPhase;
use serde_json::{Value, json};

use crate::stage::{Stage, echoing, json_of, open, respond, stage, state, status, waiting};

const NAME: &str = "TestWorkflow";
const RUN: &str = "run-123";

/// A host with a run in this phase. It asks the question `approval`.
fn host(phase: RunPhase) -> Stage {
    let host = stage(echoing(NAME));
    let mut run = state(RUN, "dafx-TestWorkflow", phase);
    run.status = Some(waiting("approval", "echo"));
    host.show([run]);
    host
}

/// The request with each value of `Accept`.
fn each(request: &HttpRequest) -> Vec<HttpRequest> {
    let with = |accept| request.clone().with_header("Accept", accept);
    let accepts = ["text/plain", "application/json", "*/*"].map(with);
    std::iter::once(request.clone()).chain(accepts).collect()
}

async fn check_status(host: &Stage, request: &HttpRequest, expected: u16) -> Value {
    let mut last = Value::Null;
    for request in each(request) {
        let (code, body) = json_of(&host.status(NAME, &request).await);
        assert_eq!(code, expected, "{body}");
        last = body;
    }
    last
}

async fn check_answer(host: &Stage, request: &HttpRequest, expected: u16) -> Value {
    let mut last = Value::Null;
    for request in each(request) {
        let (code, body) = json_of(&host.respond(NAME, &request).await);
        assert_eq!(code, expected, "{body}");
        last = body;
    }
    last
}

fn without(mut request: HttpRequest, name: &str) -> HttpRequest {
    request.route.remove(name);
    request
}

fn approve(run: &str, question: &str) -> HttpRequest {
    respond(NAME, run, question, r#"{"approved":true}"#)
}

#[tokio::test]
async fn get_workflow_status_async_missing_run_id_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let request = without(status(NAME, RUN), "instanceId");
    let body = check_status(&host, &request, 400).await;
    assert_eq!(body["error"], "Instance ID is required");
    assert_eq!(host.log().looks, 0);
}

#[tokio::test]
async fn get_workflow_status_async_unknown_run_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let body = check_status(&host, &status(NAME, "missing"), 404).await;
    assert_eq!(body, json!({"error": "Instance not found"}));
}

#[tokio::test]
async fn get_workflow_status_async_existing_run_returns_json_async() {
    let host = host(RunPhase::Running);
    let body = check_status(&host, &status(NAME, RUN), 200).await;
    assert_eq!(body["instanceId"], RUN);
    assert_eq!(body["runtimeStatus"], "Running");
    let [question] = body["pendingHumanInputRequests"]
        .as_array()
        .unwrap()
        .as_slice()
    else {
        panic!("one question");
    };
    assert_eq!(question["requestId"], "approval");
    assert_eq!(
        question["requestData"],
        open("approval", "echo")["data"]["value"]
    );
}

#[tokio::test]
async fn respond_to_workflow_async_missing_run_id_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let request = without(approve(RUN, "approval"), "instanceId");
    let body = check_answer(&host, &request, 400).await;
    assert_eq!(body["error"], "Instance ID and Request ID are required.");
}

#[tokio::test]
async fn respond_to_workflow_async_malformed_body_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let request = respond(NAME, RUN, "approval", "{ not json");
    let body = check_answer(&host, &request, 400).await;
    assert_eq!(body["error"], "Request body must be valid JSON.");
    assert_eq!(host.log().raised, []);
}

/// In .NET the name of the question is in the body, and here it is in the address.
#[tokio::test]
async fn respond_to_workflow_async_missing_event_name_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let request = without(approve(RUN, "approval"), "requestId");
    let body = check_answer(&host, &request, 400).await;
    assert_eq!(body["error"], "Instance ID and Request ID are required.");
}

#[tokio::test]
async fn respond_to_workflow_async_unknown_run_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let body = check_answer(&host, &approve("missing", "approval"), 404).await;
    assert_eq!(body, json!({"error": "Instance not found"}));
    assert_eq!(host.log().raised, []);
}

/// The status is 409, as in Python. .NET has 400.
#[tokio::test]
async fn respond_to_workflow_async_terminal_run_returns_json_error_async() {
    for phase in [
        RunPhase::Completed,
        RunPhase::Failed,
        RunPhase::Terminated,
        RunPhase::Cancelled,
    ] {
        let host = host(phase);
        check_answer(&host, &approve(RUN, "approval"), 409).await;
        assert_eq!(host.log().raised, []);
    }
}

/// .NET refuses an answer without an open question. Here it waits in the run for the question, as in Python. An id that no question of
/// this run can have is refused.
#[tokio::test]
async fn respond_to_workflow_async_unexpected_event_returns_json_error_async() {
    let host = host(RunPhase::Running);
    let request = approve(RUN, "other~0~approval");
    let body = check_answer(&host, &request, 404).await;
    assert_eq!(body, json!({"error": "Pending request not found"}));
    assert_eq!(host.log().raised, []);
}

#[tokio::test]
async fn respond_to_workflow_async_pending_event_returns_json_async() {
    let host = host(RunPhase::Running);
    let body = check_answer(&host, &approve(RUN, "approval"), 200).await;
    assert_eq!(body["instanceId"], RUN);
    assert_eq!(body["requestId"], "approval");
    let sent = (
        RUN.to_owned(),
        "approval".to_owned(),
        json!({"approved": true}),
    );
    assert_eq!(host.log().raised, vec![sent; 4]);
}
