use std::time::Duration;

use agent_framework_azurefunctions::{HttpReply, HttpRequest, WorkflowCall};
use agent_framework_durable::backend::{RunFailure, RunPhase};
use agent_framework_workflows::DataType;
use serde_json::{Value, json};

use super::read_workflow;
use crate::stage::{Notes, Stage, asking, echoing, json_of, stage, start, state};

const NAME: &str = "test_workflow";

fn hello() -> HttpRequest {
    start(NAME, json!({"message": "hello"}).to_string())
}

/// The caller waits for the run `instance-1`.
fn waiting() -> HttpRequest {
    let request = hello().with_query("waitForResponse", "true");
    request.with_query("runId", "instance-1")
}

fn host() -> Stage {
    stage(echoing(NAME)).quick()
}

async fn run(host: &Stage, request: &HttpRequest) -> HttpReply {
    host.start(NAME, request).await
}

/// The input of the only start.
fn started(host: &Stage) -> (String, String, Value) {
    let [start] = &*host.log().started else {
        panic!("one start");
    };
    (
        start.name.clone(),
        start.id.clone(),
        start.input.clone().unwrap(),
    )
}

#[tokio::test]
async fn test_wait_for_response_query_waits_with_timeout() {
    let host = host();
    let request = hello()
        .with_query("waitForResponse", "true")
        .with_query("timeoutSeconds", "30")
        .with_query("runId", "custom-run");
    let wait = read_workflow(&request).unwrap().wait;
    assert_eq!(wait, Some(Duration::from_secs(30)));

    let (code, body) = json_of(&run(&host, &request).await);

    assert_eq!(code, 200);
    assert_eq!(
        body,
        json!({
            "instanceId": "custom-run", "runtimeStatus": "Completed",
            "output": [{"message": "hello"}],
        })
    );
    let input = json!({"_durable_workflow_version": 2, "input": {"message": "hello"}});
    let expected = (
        "dafx-test_workflow".to_owned(),
        "custom-run".to_owned(),
        input,
    );
    assert_eq!(started(&host), expected);
}

#[tokio::test]
async fn test_wait_for_response_header_waits_with_default_timeout() {
    let host = host();
    let request = hello().with_header("x-ms-wait-for-response", "true");
    let wait = read_workflow(&request).unwrap().wait;
    assert_eq!(wait, Some(WorkflowCall::DEFAULT_WAIT));

    let (code, body) = json_of(&run(&host, &request).await);

    assert_eq!(code, 200);
    assert_eq!(body["runtimeStatus"], "Completed");
    assert_eq!(body["output"], json!([{"message": "hello"}]));
    assert_eq!(body["instanceId"], started(&host).1);
}

#[tokio::test]
async fn test_default_returns_async_workflow_handle() {
    let host = host();

    let (code, body) = json_of(&run(&host, &hello()).await);

    assert_eq!(code, 202);
    let id = started(&host).1;
    let base = "https://example.test/api/workflow/test_workflow";
    assert_eq!(
        body,
        json!({
            "instanceId": id,
            "statusQueryGetUri": format!("{base}/status/{id}"),
            "respondUri": format!("{base}/respond/{id}/{{requestId}}"),
            "message": "Workflow started",
        })
    );
    assert_eq!(host.log().looks, 0);
}

#[tokio::test]
async fn test_wait_timeout_returns_same_async_workflow_handle() {
    let question = || {
        let kind = DataType::named("string");
        asking(NAME, &kind, &Notes::default())
    };
    for is_missing in [false, true] {
        let (first, second) = (stage(question).quick(), stage(question).quick());
        if is_missing {
            second.go_blind();
        }
        let request = hello().with_query("runId", "instance-1");
        let expected = run(&first, &request).await;

        let request = waiting().with_query("timeoutSeconds", "1");
        let reply = run(&second, &request).await;

        assert_eq!(reply.status, 202);
        assert_eq!(
            (reply.status, &reply.content_type, &reply.body),
            (expected.status, &expected.content_type, &expected.body)
        );
    }
}

#[tokio::test]
async fn test_wait_failure_returns_domain_result() {
    let host = host();
    let mut failed = state("instance-1", "dafx-test_workflow", RunPhase::Failed);
    failed.failure = Some(RunFailure {
        kind: "a private type".into(),
        message: "Something went wrong".into(),
    });
    host.show([failed]);

    let (code, body) = json_of(&run(&host, &waiting()).await);

    assert_eq!(code, 200);
    assert_eq!(
        body,
        json!({
            "instanceId": "instance-1", "runtimeStatus": "Failed", "output": null,
            "error": "Something went wrong",
        })
    );
}

#[tokio::test]
async fn test_wait_completion_decodes_typed_output() {
    let host = host();
    let mut done = state("instance-1", "dafx-test_workflow", RunPhase::Completed);
    done.output = Some(json!([{"type": "decision", "value": {"approved": true}}]));
    host.show([done]);

    let (_, body) = json_of(&run(&host, &waiting()).await);

    assert_eq!(body["output"], json!([{"approved": true}]));
}

#[tokio::test]
async fn test_wait_terminated_returns_unexpected_status_error() {
    let host = host();
    let ended = state("instance-1", "dafx-test_workflow", RunPhase::Terminated);
    host.show([ended]);

    let reply = run(&host, &waiting()).await;

    assert_eq!(reply.status, 500);
    let text = "unexpected status 'Terminated'";
    assert!(reply.body.contains(text), "{}", reply.body);
}

/// The answer to a wrong request, and nothing started.
async fn refused(request: &HttpRequest) -> String {
    let host = host();
    let reply = run(&host, request).await;
    assert_eq!(reply.status, 400);
    assert_eq!(host.log().started.len(), 0);
    reply.body
}

#[tokio::test]
async fn test_invalid_wait_timeout_does_not_start_workflow() {
    for value in ["0", "201", "-1", "1.5", "soon", ""] {
        let request = waiting().with_query("timeoutSeconds", value);
        assert!(refused(&request).await.contains("timeoutSeconds"));
    }
}

#[tokio::test]
async fn test_invalid_wait_for_response_does_not_start_workflow() {
    let request = hello().with_query("waitForResponse", "invalid");
    assert!(refused(&request).await.contains("waitForResponse"));
}

#[tokio::test]
async fn test_wait_header_takes_precedence_over_invalid_query() {
    let host = host();
    let request = hello()
        .with_header("x-ms-wait-for-response", "false")
        .with_query("waitForResponse", "invalid");

    let reply = run(&host, &request).await;

    assert_eq!(reply.status, 202);
    assert_eq!(host.log().looks, 0);
}

#[tokio::test]
async fn test_invalid_run_id_does_not_start_workflow() {
    let long = "x".repeat(101);
    let wrong = [
        "",
        "@workflow",
        "workflow/123",
        "workflow\\123",
        "workflow#123",
        "workflow?123",
        "workflow\n123",
        &long,
    ];
    for id in wrong {
        let request = hello().with_query("runId", id);
        assert!(refused(&request).await.contains("runId"), "{id}");
    }
}
