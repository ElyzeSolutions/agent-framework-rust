use std::time::Duration;

use agent_framework_azurefunctions::{HttpRequest, WorkflowCall};
use serde_json::{Value, json};

use super::{json_request, read, read_workflow, request, workflow};

const HEADER: &str = "x-ms-wait-for-response";

#[track_caller]
fn waits(request: &HttpRequest) -> bool {
    read(request).unwrap().wait_for_response
}

fn body(name: &str, value: impl Into<Value>) -> HttpRequest {
    json_request(&json!({"message": "hello", name: value.into()}))
}

#[test]
fn test_wait_for_response_header_true() {
    let request = body("waitForResponse", false).with_header(HEADER, "true");

    assert!(waits(&request));
}

#[test]
fn test_wait_for_response_body_accepts_camel_case_and_legacy_names() {
    assert!(waits(&body("waitForResponse", "true")));
    assert!(!waits(&body("waitForResponse", "false")));
    assert!(waits(&body("wait_for_response", "true")));
    assert!(!waits(&body("wait_for_response", "false")));
    assert!(!waits(&body("wait_for_response", "0")));
}

#[test]
fn test_wait_for_response_query_accepts_camel_case_and_legacy_names() {
    for name in ["waitForResponse", "wait_for_response"] {
        assert!(waits(&request().with_query(name, "true")));
        assert!(!waits(&request().with_query(name, "false")));
    }
}

#[test]
fn test_wait_for_response_query_precedence() {
    let request = body("waitForResponse", "true").with_query("waitForResponse", "false");

    assert!(!waits(&request));
}

#[test]
fn test_wait_for_response_rejects_conflicting_alias_values() {
    let both = json!({"waitForResponse": "true", "wait_for_response": "false"});
    let requests = [
        request()
            .with_query("waitForResponse", "true")
            .with_query("wait_for_response", "false"),
        json_request(&both),
        json_request(&both).with_query("waitForResponse", "false"),
        json_request(&both).with_header(HEADER, "true"),
    ];

    for request in requests {
        let refusal = read(&request).unwrap_err();
        assert!(refusal.error.message().contains("waitForResponse"));
    }
}

#[test]
fn test_invalid_wait_for_response_header_falls_back_to_query() {
    let request = request()
        .with_header(HEADER, "invalid")
        .with_query("waitForResponse", "false");

    assert!(!waits(&request));
}

/// The caller of an agent waits when nobody says something. The caller of a workflow does not.
#[test]
fn test_wait_for_response_uses_configured_default() {
    assert!(waits(&request()));
    assert!(waits(&body("wait_for_response", "invalid")));
    let call = read_workflow(&workflow("waitForResponse", None)).unwrap();
    assert_eq!(call.wait, None);
}

#[test]
fn test_workflow_wait_timeout_seconds() {
    assert_eq!(WorkflowCall::DEFAULT_WAIT, Duration::from_secs(10));
    for (value, seconds) in [
        (None, 10),
        (Some("1"), 1),
        (Some("30"), 30),
        (Some("200"), 200),
    ] {
        let request = workflow("timeoutSeconds", value).with_query("waitForResponse", "true");
        let call = read_workflow(&request).unwrap();
        assert_eq!(call.wait, Some(Duration::from_secs(seconds)));
    }
}

#[test]
fn test_workflow_wait_timeout_seconds_rejects_invalid_values() {
    for value in ["0", "-1", "201", "invalid"] {
        let request = workflow("timeoutSeconds", Some(value)).with_query("waitForResponse", "true");
        let error = read_workflow(&request).unwrap_err();
        assert!(error.message().contains("between 1 and 200"), "{value}");
    }
}
