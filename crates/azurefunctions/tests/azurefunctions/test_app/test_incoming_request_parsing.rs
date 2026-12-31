use agent_framework_azurefunctions::{AnswerFormat, HttpRequest};
use serde_json::json;

use super::{json_request, read, request};

#[track_caller]
fn session(request: &HttpRequest) -> Option<String> {
    read(request).unwrap().session_id
}

#[test]
fn test_parse_plain_text_body() {
    let call = read(&request().with_body("Plain text message")).unwrap();

    assert_eq!(call.message, "Plain text message");
    assert_eq!(call.session_id, None);
    assert_eq!(call.format, AnswerFormat::Text);
}

#[test]
fn test_parse_plain_text_trims_whitespace() {
    let call = read(&request().with_body("   ")).unwrap();

    assert_eq!(call.message, "");
    assert_eq!(call.format, AnswerFormat::Text);
    assert!(call.check_message().is_err());
}

#[test]
fn test_accept_header_prefers_json() {
    let request = request()
        .with_header("accept", "application/json")
        .with_body("Plain text message");
    let call = read(&request).unwrap();

    assert_eq!(call.message, "Plain text message");
    assert_eq!(call.format, AnswerFormat::Json);
}

#[test]
fn test_extract_session_id_from_query_params() {
    let request = request().with_query("sessionId", "query-session");

    assert_eq!(session(&request).as_deref(), Some("query-session"));
}

#[test]
fn test_extract_legacy_session_id_from_query_params() {
    let request = request().with_query("session_id", "query-session");

    assert_eq!(session(&request).as_deref(), Some("query-session"));
}

#[test]
fn test_extract_legacy_thread_id_from_query_params() {
    let request = request().with_query("thread_id", "query-thread");

    assert_eq!(session(&request).as_deref(), Some("query-thread"));
}

#[test]
fn test_session_id_wins_over_matching_legacy_thread_id() {
    let query = |request: HttpRequest| {
        ["sessionId", "session_id", "thread_id"]
            .into_iter()
            .fold(request, |request, name| {
                request.with_query(name, "same-key")
            })
    };

    assert_eq!(session(&query(request())).as_deref(), Some("same-key"));
    let body = json_request(&json!({"sessionId": "same-key"}));
    assert_eq!(session(&query(body)).as_deref(), Some("same-key"));
}

#[test]
fn test_conflicting_session_identifiers_are_rejected() {
    let query = request()
        .with_query("sessionId", "query-session")
        .with_query("thread_id", "query-thread");
    let body =
        json_request(&json!({"thread_id": "body-thread"})).with_query("sessionId", "query-session");

    for request in [query, body] {
        let refusal = read(&request).unwrap_err();
        let text = refusal.error.message();
        assert!(text.contains("Conflicting session identifiers"), "{text}");
        assert!(!text.contains("query-session"), "{text}");
    }
}

#[test]
fn test_blank_session_identifiers_are_ignored() {
    let request =
        json_request(&json!({"sessionId": "   "})).with_query("thread_id", "query-thread");

    assert_eq!(session(&request).as_deref(), Some("query-thread"));
}
