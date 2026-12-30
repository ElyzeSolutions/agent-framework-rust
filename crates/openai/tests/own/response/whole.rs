//! Whole bodies: answers, and other things that a server sends.

use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_openai::response::{
    AnswerFacts, ContentFilterError, ContentFilterSeverity, RawJson, ServiceError, no_answer,
    read_body, service_error,
};
use agent_framework_transport::{TransportError, TransportErrorKind};
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::{Value, json};

use crate::answers::{context, read, set, with};

#[test]
fn an_answer_has_its_facts_and_its_text() {
    let body = with(json!({
        "id": "resp_1",
        "status": "incomplete",
        "incomplete_details": {"reason": "max_output_tokens"},
        "metadata": {"customer": "7"},
    }));
    let answer = read(&body, &context()).unwrap();
    let facts = AnswerFacts::of(&answer.raw).unwrap();
    assert_eq!(facts.status.as_deref(), Some("incomplete"));
    let reason = facts.incomplete_reason.as_deref();
    assert_eq!(reason, Some("max_output_tokens"));
    assert!(facts.error.is_none());
    let raw: &RawJson = answer.raw.get().unwrap();
    assert_eq!(raw.read::<Value>().unwrap(), body);
    assert_eq!(answer.additional_properties["customer"], "7");
}

/// A record of a message has no private text of the raw value.
#[test]
fn the_raw_text_does_not_show_in_a_log() {
    let body = with(json!({"instructions": "secret plan"}));
    let answer = read(&body, &context()).unwrap();
    let raw: &RawJson = answer.raw.get().unwrap();
    assert!(!format!("{raw:?} {answer:?}").contains("secret plan"));
}

#[test]
fn a_body_that_is_no_answer_is_an_error() {
    for body in ["", "<html>", "[]", "{}", r#"{"object":"list","data":[]}"#] {
        let error = read_body(body.as_bytes(), &context()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse, "{body}");
    }
}

/// Some gateways answer with a status of success and an error.
#[test]
fn an_error_with_a_status_of_success_is_an_error() {
    let body = json!({"error": {"code": "server_error", "message": "Down"}});
    let error = read(&body, &context()).unwrap_err();
    let cause: &ServiceError = error.downcast_ref().unwrap();
    assert_eq!(cause.message.as_deref(), Some("Down"));
}

#[test]
fn an_error_says_when_to_try_again() {
    let mut headers = HeaderMap::new();
    headers.insert("retry-after", HeaderValue::from_static("2"));
    headers.insert("apim-request-id", HeaderValue::from_static("req_1"));
    let body = br#"{"error":{"code":"429","message":"Too many requests"}}"#;
    let read = |headers: &HeaderMap| {
        let error = service_error(StatusCode::TOO_MANY_REQUESTS, headers, body);
        assert_eq!(error.kind(), ErrorKind::ChatClient);
        let cause: &ServiceError = error.downcast_ref().unwrap();
        assert_eq!(cause.status, Some(StatusCode::TOO_MANY_REQUESTS));
        assert_eq!(cause.request_id(), Some("req_1"));
        cause.retry_after()
    };
    assert_eq!(read(&headers), Some(Duration::from_secs(2)));
    headers.insert("retry-after-ms", HeaderValue::from_static("150"));
    assert_eq!(read(&headers), Some(Duration::from_millis(150)));
}

#[test]
fn an_error_can_have_any_body() {
    for body in ["", "<html>Bad gateway</html>", "[]", r#"{"error":"Down"}"#] {
        let headers = HeaderMap::new();
        let error = service_error(StatusCode::BAD_GATEWAY, &headers, body.as_bytes());
        assert_eq!(error.kind(), ErrorKind::ChatClient);
        assert!(error.to_string().contains("HTTP 502"), "{error}");
    }
}

/// A level that this version does not know must not hide that the filter stopped the request.
#[test]
fn the_content_filter_can_have_a_new_level() {
    let body = json!({"error": {"code": "content_filter", "innererror": {
        "content_filter_result": {
            "hate": {"filtered": true, "severity": "extreme"},
            "jailbreak": {"filtered": false, "detected": true},
            "odd": 5,
        },
    }}});
    let headers = HeaderMap::new();
    let body = body.to_string();
    let error = service_error(StatusCode::BAD_REQUEST, &headers, body.as_bytes());
    let filter: &ContentFilterError = error.detail().unwrap();
    let extreme = ContentFilterSeverity::Other("extreme".into());
    assert_eq!(filter.results["hate"].severity, extreme);
    assert!(filter.results["jailbreak"].detected);
    assert!(!filter.results["odd"].filtered);
}

#[test]
fn a_request_without_an_answer_keeps_its_cause() {
    let cause = TransportError::new(TransportErrorKind::Connect, "no route to the host");
    let error = no_answer(cause);
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.to_string().contains("no route to the host"));
    let cause: &TransportError = error.downcast_ref().unwrap();
    assert_eq!(cause.kind(), TransportErrorKind::Connect);
}

/// The names of the types in the answer do not decide its messages: each message of the service is one.
#[test]
fn a_later_message_starts_only_with_another_id() {
    let message = |id: Option<&str>, text: &str| {
        let mut item = json!({
            "type": "message",
            "content": [{"type": "output_text", "text": text}],
        });
        set(&mut item, json!({"id": id}));
        item
    };
    let output = json!([
        message(Some("msg_1"), "a"),
        message(None, "b"),
        message(Some("msg_1"), "c"),
        message(Some("msg_2"), "d"),
    ]);
    let answer = read(&with(json!({"output": output})), &context()).unwrap();
    let texts: Vec<_> = answer.messages.iter().map(|it| it.contents.len()).collect();
    assert_eq!(texts, [3, 1]);
    assert_eq!(answer.messages[1].message_id.as_deref(), Some("msg_2"));
}
