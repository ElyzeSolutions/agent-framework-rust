use agent_framework_core::ChatOptions;
use agent_framework_testkit::Logs;
use http::StatusCode;
use serde_json::{Value, json};

use crate::agents::{agent_client, body_with, builder, named, reference, rest_of};
use crate::foundry::{given, read, send};
use crate::requests::{Service, hello, open};

/// The body of a request with these open options.
fn body(options: Value) -> Value {
    body_with(&agent_client(&Service::new()), open(options))
}

fn with_model(model: &str) -> ChatOptions {
    ChatOptions {
        model: Some(model.into()),
        ..ChatOptions::default()
    }
}

fn continuing(id: &str) -> ChatOptions {
    ChatOptions {
        conversation_id: Some(id.into()),
        ..ChatOptions::default()
    }
}

#[test]
fn test_foundry_agent_basic_call_does_not_request_unsupported_encrypted_reasoning() {
    for store in [None, Some(false)] {
        let service = Service::new();
        let options = ChatOptions {
            store,
            ..ChatOptions::default()
        };
        let answer = send(&agent_client(&service), hello(options)).unwrap();
        assert_eq!(answer.response_id.as_deref(), Some("resp_test"));
        assert_eq!(service.body().get("include"), None);
    }
}

#[test]
fn test_foundry_agent_preserves_caller_requested_encrypted_reasoning() {
    let include = json!(["reasoning.encrypted_content"]);
    let service = Service::new();
    let options = open(json!({"include": include.clone()}));
    send(&agent_client(&service), hello(options)).unwrap();
    assert_eq!(service.body()["include"], include);
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_warns_for_deprecated_isolation_key() {
    let logs = Logs::start();
    let body = body(json!({"isolation_key": "tenant-123"}));
    assert_eq!(body.get("isolation_key"), None);
    let [warning] = <[_; 1]>::try_from(logs.warnings()).unwrap();
    assert!(warning.contains("isolation_key"), "{warning}");
    assert!(
        warning.contains("no longer has any effect") && !warning.contains("tenant-123"),
        "{warning}"
    );
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_strips_model_for_hosted_session() {
    let mut options = open(json!({"extra_body": {"agent_session_id": "agent-session-123"}}));
    options.model = Some("gpt-4.1".into());
    options.conversation_id = Some("resp_abc".into());
    let body = body_with(&agent_client(&Service::new()), options);
    assert_eq!(body.get("model"), None);
    assert_eq!(body["previous_response_id"], "resp_abc");
    assert_eq!(body["agent_session_id"], "agent-session-123");
    assert_eq!(body["agent_reference"], reference());
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_preserves_explicit_model_first_turn() {
    let body = body_with(&agent_client(&Service::new()), with_model("gpt-4.1"));
    let expected = json!({"model": "gpt-4.1", "agent_reference": reference()});
    assert_eq!(rest_of(body), expected);
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_injects_agent_reference_first_turn() {
    let client = named(&Service::new()).agent_version("2").build().unwrap();
    let expected = json!({"name": "test-agent", "type": "agent_reference", "version": "2"});
    let body = rest_of(body_with(&client, ChatOptions::default()));
    assert_eq!(body, json!({"agent_reference": expected}));
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_agent_reference_omits_version_when_unset() {
    assert_eq!(
        rest_of(body(json!({}))),
        json!({"agent_reference": reference()})
    );
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_skips_agent_reference_when_allow_preview() {
    let client = builder().project(given(&Service::new()));
    let client = client.agent_name("hosted-agent").agent_version("3");
    let client = client.allow_preview(true).build().unwrap();
    let body = rest_of(body_with(&client, with_model("gpt-4.1")));
    assert_eq!(body, json!({"model": "gpt-4.1"}));
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_respects_caller_agent_reference() {
    let own = json!({"name": "override-agent", "type": "agent_reference", "version": "5"});
    let body = body(json!({"extra_body": {"agent_reference": own.clone()}}));
    assert_eq!(body.get("model"), None);
    assert_eq!(body["agent_reference"], own);
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_preserves_model_for_resp_continuation() {
    let mut options = continuing("resp_abc123");
    options.model = Some("gpt-4.1".into());
    let body = body_with(&agent_client(&Service::new()), options);
    assert_eq!(body["model"], "gpt-4.1");
    assert_eq!(body["previous_response_id"], "resp_abc123");
    assert_eq!(body.get("agent_session_id"), None);
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_preserves_both_session_ids() {
    let more = json!({"custom": "value", "agent_session_id": "agent-session-123"});
    let mut options = open(json!({"extra_body": more}));
    options.conversation_id = Some("caresp_123".into());
    let body = rest_of(body_with(&agent_client(&Service::new()), options));
    let expected = json!({
        "custom": "value",
        "agent_session_id": "agent-session-123",
        "agent_reference": reference(),
        "previous_response_id": "caresp_123",
    });
    assert_eq!(body, expected);
}

#[test]
fn test_raw_foundry_agent_chat_client_parse_response_preserves_conversation_and_agent_session_ids()
{
    let fields = json!({"id": "caresp_123", "agent_session_id": "agent-session-123"});
    let service = crate::agents::answers(&crate::agents::answered("hi", fields));
    let answer = send(&agent_client(&service), hello(ChatOptions::default())).unwrap();
    assert_eq!(answer.conversation_id.as_deref(), Some("caresp_123"));
    let id = &answer.additional_properties["agent_session_id"];
    assert_eq!(id, "agent-session-123");
}

#[test]
fn test_raw_foundry_agent_chat_client_parse_chunk_preserves_conversation_and_agent_session_ids() {
    let response = json!({"id": "caresp_123", "agent_session_id": "agent-session-123"});
    let created = json!({"type": "response.created", "response": response});
    let end = json!({"type": "response.completed", "response": {"id": "caresp_123"}});
    let events = crate::answers::body(&[created, end]);
    let service = Service::with_text(StatusCode::OK, events);
    let read = read(&agent_client(&service), hello(ChatOptions::default()));
    let first = &read.updates[0];
    assert_eq!(first.conversation_id.as_deref(), Some("caresp_123"));
    let properties = first.additional_properties.as_ref().unwrap();
    assert_eq!(properties["agent_session_id"], "agent-session-123");
    // The complete answer has it too.
    let id = &read.answer().additional_properties["agent_session_id"];
    assert_eq!(id, "agent-session-123");
}

#[test]
fn test_raw_foundry_agent_chat_client_check_model_presence_is_noop() {
    assert_eq!(body(json!({})).get("model"), None);
}
