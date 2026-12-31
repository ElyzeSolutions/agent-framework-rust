use agent_framework_azurefunctions::{AgentCall, AnswerFormat, HttpRequest, WorkflowCall};
use http::{Method, StatusCode};
use serde_json::{Value, json};

const LIMIT: usize = 1000;

fn request(body: &Value) -> HttpRequest {
    HttpRequest::new(Method::POST, "https://h/api/agents/a/run?code=SECRET")
        .with_header("Content-Type", "application/json; charset=utf-8")
        .with_header("x-functions-key", "SECRET")
        .with_body(body.to_string())
}

#[track_caller]
fn refused(request: &HttpRequest) -> (StatusCode, String) {
    let refusal = AgentCall::read(request, LIMIT).unwrap_err();
    (refusal.error.status(), refusal.error.message().to_owned())
}

/// With the role `system`, the text of a caller would be an instruction for the agent.
#[test]
fn a_caller_has_only_the_role_of_a_user() {
    for role in ["system", "assistant", "tool", "developer"] {
        let (status, _) = refused(&request(&json!({"message": "hi", "role": role})));
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for role in [json!("user"), json!(" User "), json!(""), Value::Null] {
        let request = request(&json!({"message": "hi", "role": role}));
        assert!(AgentCall::read(&request, LIMIT).is_ok());
    }
}

#[test]
fn a_body_above_the_limit_is_refused_before_somebody_reads_it() {
    let request = request(&json!({"message": "x".repeat(LIMIT)}));

    assert_eq!(refused(&request).0, StatusCode::PAYLOAD_TOO_LARGE);
    let error = WorkflowCall::read(&request, LIMIT).unwrap_err();
    assert_eq!(error.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// The id goes into a header of the answer and into the address of an entity.
#[test]
fn an_id_of_a_session_is_short_and_has_no_control_character() {
    for id in ["a\r\nSet-Cookie: x=1", "a\0b", &"x".repeat(257)] {
        let (status, text) = refused(&request(&json!({"message": "hi", "sessionId": id})));
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(text.starts_with("Invalid session ID"), "{text}");
    }
}

#[test]
fn a_caller_can_name_its_request() {
    let body = json!({"message": "hi", "correlationId": "turn-1"});
    let call = AgentCall::read(&request(&body), LIMIT).unwrap();
    assert_eq!(call.correlation_id.as_deref(), Some("turn-1"));

    refused(&request(&body).with_query("correlationId", "turn-2"));
    refused(&request(&json!({"message": "hi", "correlationId": "a b"})));
    refused(&request(
        &json!({"message": "hi", "correlationId": "x".repeat(101)}),
    ));
}

#[test]
fn a_message_that_is_no_text_goes_as_json_and_null_is_no_message() {
    let message = |value: Value| {
        let call = AgentCall::read(&request(&json!({"message": value})), LIMIT);
        call.unwrap().message
    };
    assert_eq!(message(json!({"a": 1})), r#"{"a":1}"#);
    assert_eq!(message(Value::Null), "");
}

#[test]
fn a_wrong_body_says_nothing_about_its_content() {
    let request = request(&json!({})).with_body("{\"password\": PRIVATE");
    let refusal = AgentCall::read(&request, LIMIT).unwrap_err();

    assert_eq!(refusal.error.message(), "Invalid JSON");
    assert_eq!(refusal.format, AnswerFormat::Json);
}

#[test]
fn debug_shows_no_key_and_no_text() {
    let request = request(&json!({"message": "PRIVATE", "sessionId": "PRIVATE"}));
    let call = AgentCall::read(&request, LIMIT).unwrap();
    let start = WorkflowCall::read(&request, LIMIT).unwrap();

    let text = format!("{request:?} {call:?} {start:?}");
    assert!(!text.contains("SECRET"), "{text}");
    assert!(!text.contains("PRIVATE"), "{text}");
}

#[test]
fn the_input_of_a_workflow_is_json_or_a_text() {
    let input = |body: &str| {
        let request = HttpRequest::new(Method::POST, "https://h").with_body(body.to_owned());
        WorkflowCall::read(&request, LIMIT).map(|call| call.input)
    };
    assert_eq!(input("{\"a\": 1}").unwrap(), json!({"a": 1}));
    assert_eq!(input("order 7").unwrap(), json!("order 7"));
    assert_eq!(input("").unwrap_err().message(), "Request body is required");
}
