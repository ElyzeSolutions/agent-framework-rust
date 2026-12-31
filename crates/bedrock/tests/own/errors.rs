//! Answers without success.

use std::time::Duration;

use agent_framework_bedrock::response::{ServiceError, service_error};
use agent_framework_core::types::{Error, ErrorKind};
use http::{HeaderMap, StatusCode};
use serde_json::json;

use crate::service::{Service, client_of, hello, streamed, whole};

fn error(status: u16, headers: &[(&'static str, &'static str)], body: &str) -> Error {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.insert(*name, value.parse().unwrap());
    }
    let status = StatusCode::from_u16(status).unwrap();
    service_error(status, &map, body.as_bytes(), "test-model")
}

fn cause(error: &Error) -> &ServiceError {
    error.downcast_ref().unwrap()
}

#[tokio::test]
async fn both_kinds_of_answers_can_fail() {
    let status = StatusCode::FORBIDDEN;
    let service = Service::refusing(status, "AccessDeniedException", "No access to the model");
    let client = client_of(&service, "test-model");
    let errors = [
        whole(&client, hello()).await.unwrap_err(),
        streamed(&client, hello()).await.unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidAuth);
        assert_eq!(cause(&error).status, Some(status));
        assert!(error.message().contains("No access to the model"));
    }
}

#[test]
fn a_program_learns_what_it_needs_for_a_retry() {
    let headers = [
        (
            "x-amzn-errortype",
            "ThrottlingException:http://internal.example.com/",
        ),
        ("x-amzn-requestid", "req-1"),
        ("retry-after", "2.5"),
    ];
    let error = error(429, &headers, r#"{"message": "Slow down"}"#);
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    let cause = cause(&error);
    assert_eq!(cause.status.unwrap().as_u16(), 429);
    assert_eq!(cause.code.as_deref(), Some("ThrottlingException"));
    assert_eq!(cause.request_id(), Some("req-1"));
    assert_eq!(cause.retry_after(), Some(Duration::from_millis(2500)));
}

#[test]
fn the_error_of_a_gateway_is_readable() {
    let page = error(502, &[], &format!("  Bad gateway {}", "é".repeat(9000)));
    let message = cause(&page).message.as_deref().unwrap();
    assert!(message.starts_with("Bad gateway"));
    assert_eq!(message.chars().count(), 500);
    let empty = error(503, &[("retry-after", "-1")], "");
    assert_eq!(cause(&empty).message, None);
    assert_eq!(cause(&empty).retry_after(), None);
    let typed = json!({"__type": "com.amazon#ValidationException", "Message": "Wrong"});
    let typed = error(400, &[], &typed.to_string());
    assert_eq!(cause(&typed).code.as_deref(), Some("ValidationException"));
    assert_eq!(cause(&typed).message.as_deref(), Some("Wrong"));
}

#[test]
fn an_error_does_not_show_the_headers() {
    let error = error(500, &[("set-cookie", "hidden=1")], "{}");
    let text = format!("{error:?} {error} {:?}", cause(&error));
    assert!(!text.contains("hidden"), "{text}");
}
