use std::time::Duration;

use agent_framework_azurefunctions::{HttpRequest, RequestError, WorkflowCall};
use http::Method;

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
