use std::time::Duration;

use agent_framework_azurefunctions::{HttpRequest, RequestError, WorkflowCall};
use agent_framework_durable::backend::RunPhase;
use agent_framework_workflows::Workflow;
use http::Method;
use serde_json::{Value, json};

use crate::stage::{broken, echoing, json_of, respond, single, stage, start, state, status};

fn read(header: Option<&str>, query: &[(&str, &str)]) -> Result<WorkflowCall, RequestError> {
    let url = "http://localhost/api/workflow/orders/run";
    let mut request = HttpRequest::new(Method::POST, url).with_body("{}");
    if let Some(value) = header {
        request = request.with_header("x-ms-wait-for-response", value);
    }
    for (name, value) in query {
        request = request.with_query(*name, *value);
    }
    WorkflowCall::read(&request, 1024)
}

/// The old name belongs to the agents. A workflow never had it.
#[test]
fn should_wait_for_response_only_honors_the_workflow_parameter() {
    let waits = |name| read(None, &[(name, "true")]).unwrap().wait;
    assert_eq!(waits("waitForResponse"), Some(Duration::from_secs(10)));
    assert_eq!(waits("wait_for_response"), None);
}

#[test]
fn try_get_workflow_wait_for_response_validates_query_after_header() {
    for (header, query, expected) in [
        (None, None, Some(false)),
        (Some("invalid"), None, Some(false)),
        (Some("invalid"), Some("true"), Some(true)),
        (Some("false"), Some("invalid"), Some(false)),
        (None, Some("invalid"), None),
    ] {
        let query: Vec<_> = query
            .map(|value| ("waitForResponse", value))
            .into_iter()
            .collect();
        let waits = read(header, &query).map(|call| call.wait.is_some());
        assert_eq!(waits.ok(), expected, "{header:?} {query:?}");
    }
}

#[test]
fn try_validate_workflow_run_id_enforces_durable_task_contract() {
    assert_eq!(read(None, &[]).unwrap().run_id, None);
    let longest = "x".repeat(100);
    for id in ["workflow-123", &longest] {
        let call = read(None, &[("runId", id)]).unwrap();
        assert_eq!(call.run_id.as_deref(), Some(id));
    }
    let too_long = "x".repeat(101);
    for id in [
        "",
        "@workflow",
        "workflow/123",
        "workflow\\123",
        "workflow#123",
        "workflow?123",
        "workflow\n123",
        &too_long,
    ] {
        assert!(read(None, &[("runId", id)]).is_err(), "{id:?}");
    }
}

/// A run of another workflow does not exist for the caller of this one.
#[tokio::test]
async fn is_orchestration_owned_by_workflow_validates_correctly() {
    for (run, is_owned) in [
        ("dafx-MyWorkflow", true),
        ("dafx-myworkflow", true),
        ("dafx-MYWORKFLOW", true),
        ("dafx-OtherWorkflow", false),
        ("dafx-PrivilegedWorkflow", false),
        ("MyWorkflow", false),
    ] {
        let host = stage(echoing("MyWorkflow"));
        host.show([state("run-1", run, RunPhase::Running)]);
        let request = status("MyWorkflow", "run-1");
        let shown = host.status("MyWorkflow", &request).await.status.as_u16();
        let answer = respond("MyWorkflow", "run-1", "approval", "true");
        let sent = host.respond("MyWorkflow", &answer).await.status.as_u16();
        let expected = if is_owned { 200 } else { 404 };
        assert_eq!((shown, sent), (expected, expected), "{run}");
        assert_eq!(host.log().raised.len(), usize::from(is_owned));
    }
}

const NAME: &str = "TestWorkflow";
const RUN: &str = "workflow-123";

/// A caller that wants this type of answer.
fn caller(accept: Option<&str>) -> HttpRequest {
    let request = start(NAME, r#""input""#).with_query("runId", RUN);
    match accept {
        Some(accept) => request.with_header("Accept", accept),
        None => request,
    }
}

const TEXT: Option<&str> = Some("text/plain");

#[tokio::test]
async fn should_return_workflow_json_defaults_to_json_unless_only_text_is_accepted() {
    for (accept, is_json) in [
        (None, true),
        (Some("application/json"), true),
        (Some("application/*"), true),
        (Some("*/*"), true),
        (Some("text/plain"), false),
        (Some("text/*"), false),
        (Some("text/plain, application/json"), true),
        (Some("text/plain, application/json;q=0"), false),
        (Some("text/plain;q=0"), true),
        (Some("image/png"), true),
        (Some("not-a-media-type"), true),
        (Some("not-a-media-type, text/plain"), false),
    ] {
        let reply = stage(echoing(NAME)).start(NAME, &caller(accept)).await;
        assert_eq!(reply.status, 202);
        let is_found = reply.content_type == "application/json";
        assert_eq!(is_found, is_json, "{accept:?}");
    }
}

#[tokio::test]
async fn wait_for_workflow_completion_async_timeout_returns_async_workflow_response_async() {
    for accept in [None, TEXT] {
        let expected = stage(echoing(NAME)).start(NAME, &caller(accept)).await;
        // Nobody does the steps of this host.
        let host = stage(echoing(NAME));
        let request = caller(accept).with_query("waitForResponse", "true");
        let request = request.with_query("timeoutSeconds", "1");
        assert_eq!(host.start(NAME, &request).await, expected);
        assert!(host.log().looks > 0);
    }
}

#[tokio::test]
async fn create_workflow_accepted_response_async_honors_content_negotiation_async() {
    let host = stage(echoing(NAME));
    let (code, body) = json_of(&host.start(NAME, &caller(None)).await);
    assert_eq!(code, 202);
    assert_eq!(body["instanceId"], RUN);
    assert_eq!(body["message"], "Workflow started");

    let reply = stage(echoing(NAME)).start(NAME, &caller(TEXT)).await;
    assert_eq!(reply.status, 202);
    assert!(reply.content_type.starts_with("text/plain"));
    let expected =
        "Workflow orchestration started for TestWorkflow. Orchestration runId: workflow-123";
    assert_eq!(reply.body, expected);
}

/// The answers of a host whose workflow ends at once: as JSON and as a text.
async fn ended(make: fn() -> Workflow) -> (Value, String) {
    let wait = |accept| caller(accept).with_query("waitForResponse", "true");
    let host = stage(make).quick();
    let (code, body) = json_of(&host.start(NAME, &wait(None)).await);
    assert_eq!(code, 200);
    let reply = stage(make).quick().start(NAME, &wait(TEXT)).await;
    assert_eq!(reply.status, 200);
    assert!(reply.content_type.starts_with("text/plain"));
    (body, reply.body)
}

#[tokio::test]
async fn wait_for_workflow_completion_async_completed_honors_content_negotiation_async() {
    let (body, text) = ended(echoing_input).await;
    let expected = json!({"instanceId": RUN, "runtimeStatus": "Completed", "output": ["input"]});
    assert_eq!(body, expected);
    assert_eq!(text, "input");
}

fn echoing_input() -> Workflow {
    echoing(NAME)()
}

#[tokio::test]
async fn wait_for_workflow_completion_async_failed_honors_content_negotiation_async() {
    for is_silent in [false, true] {
        for accept in [None, TEXT] {
            let host = stage(|| single(NAME, &broken("start", "the step broke"))).quick();
            if is_silent {
                let mut run = state(RUN, "dafx-TestWorkflow", RunPhase::Failed);
                run.failure = None;
                host.show([run]);
            }
            let request = caller(accept).with_query("waitForResponse", "true");
            let reply = host.start(NAME, &request).await;
            assert_eq!(reply.status, 200);
            let text = if accept.is_some() {
                reply.body
            } else {
                let (_, body) = json_of(&reply);
                assert_eq!(body["runtimeStatus"], "Failed");
                body["error"].as_str().unwrap().to_owned()
            };
            if is_silent {
                assert_eq!(text, "Unknown error");
            } else {
                // The text of the step stays in the program.
                assert!(text.contains("Executor 'start' failed"), "{text}");
                assert!(!text.contains("the step broke"), "{text}");
            }
        }
    }
}

#[tokio::test]
async fn run_workflow_orchestration_http_trigger_async_validation_error_honors_content_negotiation_async()
 {
    let host = stage(echoing(NAME));
    let mut request = caller(None).with_body("");
    let (code, body) = json_of(&host.start(NAME, &request).await);
    assert_eq!(code, 400);
    let error = body["error"].as_str().unwrap().to_owned();

    request = request.with_header("Accept", "text/plain");
    let reply = host.start(NAME, &request).await;
    assert_eq!(reply.status, 400);
    assert!(reply.content_type.starts_with("text/plain"));
    assert_eq!(reply.body, error);
    assert_eq!(host.log().started.len(), 0);
}
