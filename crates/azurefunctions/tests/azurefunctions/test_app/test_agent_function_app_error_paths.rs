use std::time::Duration;

use agent_framework_azurefunctions::{AnswerFormat, AppSettings};
use agent_framework_durable::{DurableClient, MemoryHub, Polling};
use serde_json::{Value, json};

use super::{json_request, read, request};
use crate::host::{Echo, Host, app};

/// The settings are typed here. What is left is a number of reads that makes no sense.
#[test]
fn test_init_with_invalid_max_poll_retries() {
    let polling = Polling::every(Duration::from_secs(1), 0);

    assert_eq!(polling.limit, Duration::from_secs(1));
}

/// A pause of zero would read without an end.
#[test]
fn test_init_with_invalid_poll_interval_seconds() {
    assert!(Polling::every(Duration::ZERO, 3).first > Duration::ZERO);

    let mut polling = AppSettings::default().polling;
    polling.first = Duration::ZERO;
    let client = DurableClient::new(MemoryHub::new()).with_polling(polling);
    assert!(client.polling().first > Duration::ZERO);
}

#[test]
fn test_get_agent_raises_for_unregistered_agent() {
    let app = app([Echo::named("RegisteredAgent")]);

    let error = app.orchestrated_agent("UnknownAgent").unwrap_err();

    let text = "Agent 'UnknownAgent' is not registered";
    assert!(error.to_string().contains(text), "{error}");
}

/// The text of an answer: the one of the agent, or the one of the error.
#[tokio::test]
async fn test_convert_payload_to_text_with_response_key() {
    let host = Host::of(Echo::named("TestAgent"));
    let reply = host.run("TestAgent", &request().with_body("Hi")).await;
    assert_eq!(
        (reply.status.as_u16(), reply.body.as_str()),
        (200, "echo: Hi")
    );

    let host = Host::of(Echo::failing("TestAgent"));
    let reply = host.run("TestAgent", &request().with_body("Hi")).await;
    assert_eq!(reply.status, 500);
    assert!(!reply.body.is_empty() && !reply.body.starts_with('{'));
}

#[tokio::test]
async fn test_create_session_id_with_session_key() {
    let host = Host::of(Echo::named("TestAgent"));
    let run = async |request| {
        host.run("TestAgent", &request).await;
        host.signals().last().unwrap().entity.key().to_owned()
    };

    let known = request()
        .with_body("Hi")
        .with_query("sessionId", "my-session-123");
    assert_eq!(run(known).await, "my-session-123");
    assert_ne!(run(request().with_body("Hi")).await, "");
}

#[test]
fn test_resolve_session_id_from_body() {
    for (name, id) in [
        ("sessionId", "body-session-123"),
        ("session_id", "body-session-123"),
        ("thread_id", "body-thread-123"),
    ] {
        let call = read(&json_request(&json!({name: id}))).unwrap();

        assert_eq!(call.session_id.as_deref(), Some(id));
    }
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_blank_session_id_falls_back_to_thread_id() {
    let host = Host::of(Echo::named("TestAgent"));
    let arguments = json!({"query": "q", "sessionId": "   ", "threadId": "legacy-key"});

    host.tool("TestAgent", &json!({"arguments": arguments}))
        .await
        .unwrap();

    assert_eq!(host.signal().entity.key(), "legacy-key");
}

#[test]
fn test_select_body_parser_json_content_type() {
    for kind in ["application/json", "application/vnd.api+json"] {
        let request = request()
            .with_header("Content-Type", kind)
            .with_body(r#"{"message": "Hi"}"#);
        let call = read(&request).unwrap();

        assert_eq!(call.message, "Hi");
        assert_eq!(call.format, AnswerFormat::Json);
    }
}

#[test]
fn test_accepts_json_response_with_accept_header() {
    let format = |request| read(&request).unwrap().format;

    let accepts = request()
        .with_body("Hi")
        .with_header("accept", "application/json");
    assert_eq!(format(accepts), AnswerFormat::Json);
    assert_eq!(format(request().with_body("Hi")), AnswerFormat::Text);
}

#[test]
fn test_parse_json_body_invalid_type() {
    let refusal = read(&json_request(&json!(["not", "a", "dict"]))).unwrap_err();

    let text = refusal.error.message();
    assert!(text.contains("Invalid JSON payload"), "{text}");
}

#[test]
fn test_coerce_to_bool_with_none() {
    let tools = |value: Value| {
        let body = json!({"message": "Hi", "enable_tool_calls": value});
        read(&json_request(&body)).unwrap().enable_tool_calls
    };

    assert!(tools(json!(1)) && !tools(json!(0)));
    assert!(tools(json!("true")) && !tools(json!("false")));
    assert!(!tools(json!([])));
}
