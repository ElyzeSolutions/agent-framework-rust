//! A request that the service refused, and an answer that it stopped.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_openai::response::{ContentFilterError, ServiceError, service_error};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::answers::{context, stream, stream_with};

fn bad_request(body: &Value) -> Error {
    let body = body.to_string();
    service_error(StatusCode::BAD_REQUEST, &HeaderMap::new(), body.as_bytes())
}

/// The status arrives before the first event. So a stream and a whole answer have the same error.
fn check_content_filter(message: &str) {
    let cases = [
        (
            "ResponsibleAIPolicyViolation",
            "ResponsibleAIPolicyViolation",
        ),
        ("ContentFiltered", "ContentFiltered"),
        ("FutureContentFilterCode", "Unknown"),
    ];
    for (inner_code, expected) in cases {
        let details = json!({
            "code": "content_filter",
            "message": message,
            "innererror": {"code": inner_code},
        });
        let error = bad_request(&json!({"error": details}));

        assert_eq!(error.kind(), ErrorKind::ChatClientContentFilter);
        let text = error.to_string();
        assert!(
            text.contains("service encountered a content error"),
            "{text}"
        );
        let filter: &ContentFilterError = error.detail().unwrap();
        assert_eq!(filter.code.as_str(), expected);
        let cause: &ServiceError = error.downcast_ref().unwrap();
        assert_eq!(cause.message.as_deref(), Some(message));
        assert_eq!(
            serde_json::from_slice::<Value>(&cause.body).unwrap(),
            details
        );
    }
}

#[test]
fn test_content_filter_exception() {
    check_content_filter("Content filter error");
}

#[test]
fn test_streaming_content_filter_exception_handling() {
    check_content_filter("Content filtered in stream");
}

#[test]
fn test_bad_request_error_non_content_filter() {
    let details = json!({"code": "invalid_request", "message": "Invalid request"});
    let error = bad_request(&json!({"error": details}));
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.to_string().contains("failed to complete the prompt"));
}

#[test]
fn test_service_response_exception_includes_original_error_details() {
    let message = "Request rate limit exceeded";
    let error = bad_request(&json!({"error": {"code": "rate_limit", "message": message}}));
    let text = error.to_string();
    assert!(
        text.contains("service failed to complete the prompt:"),
        "{text}"
    );
    assert!(text.contains(message), "{text}");
}

#[test]
fn test_streaming_error_event_raises_chat_client_exception() {
    let read = stream(&[json!({
        "type": "error",
        "code": "server_error",
        "message": "The response stream failed.",
        "param": "input",
        "sequence_number": 2,
    })]);
    assert_eq!(read.error().kind(), ErrorKind::ChatClient);
    let expected =
        "OpenAI streaming error: server_error: The response stream failed. (parameter: input)";
    let text = read.error().to_string();
    assert!(text.contains(expected), "{text}");
}

/// Structured output has no path of its own here. The token of a resumed answer is a part of the request and is not kept, so there is
/// nothing to remove.
#[test]
fn test_streaming_error_event_preserves_provider_details() {
    for resumes in [false, true] {
        for code in [Some("server_error"), Some("rate_limit_exceeded"), None] {
            for param in [Some("input"), None] {
                let event = json!({
                    "type": "error",
                    "code": code,
                    "message": "The response stream failed.",
                    "param": param,
                    "sequence_number": 2,
                });
                let mut context = context();
                context.continues = resumes.then(|| "resp_stream_error".into());
                let read = stream_with(std::slice::from_ref(&event), context);

                assert!(read.updates.is_empty(), "an error gives no update");
                assert_eq!(read.error().kind(), ErrorKind::ChatClient);
                let cause: &ServiceError = read.error().downcast_ref().unwrap();
                assert_eq!(cause.code.as_deref(), code);
                assert_eq!(
                    cause.message.as_deref(),
                    Some("The response stream failed.")
                );
                assert_eq!(cause.param.as_deref(), param);
                assert_eq!(serde_json::from_slice::<Value>(&cause.body).unwrap(), event);
            }
        }
    }
}
