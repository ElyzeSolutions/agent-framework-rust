//! What an answer becomes.

use agent_framework_core::types::{ChatResponse, ErrorKind, FinishReason, Message, UsageDetails};
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::TransportErrorKind;
use agent_framework_typesafe::SystemOneResponse;
use http::StatusCode;
use serde_json::json;

use crate::service::{asking, body, choice, client_of, hello, noul, reply, send, with_tool};

/// Checks the usual answer.
pub fn check_usual(answer: &ChatResponse) {
    assert_eq!(answer.response_id.as_deref(), Some("request-123"));
    assert_eq!(answer.model.as_deref(), Some("jev-latest"));
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    let usage = answer.usage_details.as_ref().unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(12));
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(4));
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(16));
    let answers = answer.raw.get::<SystemOneResponse>().unwrap();
    assert_eq!(answers.noul("urgent"), Some(0.9));
    let parsed: SystemOneResponse = answer.parse().unwrap().unwrap();
    assert_eq!(parsed.answers, answers.answers);
    assert!(answer.text().contains("\"urgent\""));
}

fn error_of(reply: HttpReply) -> agent_framework_core::types::Error {
    let server = FakeTransport::new().reply(reply);
    send(&client_of(&server), hello(), asking()).unwrap_err()
}

#[test]
fn test_unexpected_sdk_exception_is_wrapped() {
    let error = error_of(HttpReply::Fail(TransportErrorKind::Other));
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.message().contains("TypeSafe request failed"));
}

#[test]
fn test_unexpected_response_type_is_rejected() {
    for wrong in [
        json!([]),
        json!("text"),
        json!({}),
        json!({"model": "jev-latest", "usage": {}, "answers": []}),
        body(json!({"urgent": {"type": "noul", "noul": "yes"}})),
        body(json!({"urgent": {"noul": 1.0}})),
    ] {
        let error = error_of(HttpReply::json(&wrong));
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        assert!(error.message().contains("Invalid response data"));
    }
}

#[test]
fn test_raw_client_decodes_closed_set_arguments_and_omits_optional_defaults() {
    let schema = json!({
        "type": "object",
        "properties": {
            "value": {"enum": [1, "1"]},
            "unit": {"enum": ["celsius", "fahrenheit"], "default": "celsius"},
            "detailed": {"type": "boolean"},
            "tags": {"type": "array", "items": {"enum": ["forecast", "alerts"], "type": "string"}},
        },
        "required": ["value", "detailed", "tags"],
    });
    let server = FakeTransport::new().reply(reply(json!({
        "urgent": noul(0.1),
        "__af_tool__.t0.a0.value": noul(0.9),
        "__af_tool__.t0.a1.m0": noul(0.2),
        "__af_tool__.t0.a1.m1": noul(0.8),
        "__af_tool__.t0.a2.present": noul(0.0),
        "__af_tool__.t0.a2.value": choice("v0"),
        "__af_tool__.t0.a3.value": choice("v1"),
    })));
    let tool = Tool::declaration("inspect", "Inspect a configured item.", schema);
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::function("inspect")),
        ..with_tool(tool)
    };
    let messages = vec![Message::user("inspect string one in detail with alerts")];
    let answer = send(&client_of(&server), messages, options).unwrap();
    assert_eq!(answer.text(), "");
    assert!(answer.raw.get::<SystemOneResponse>().is_none());
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    let call = answer.messages[0].contents[0].as_function_call().unwrap();
    assert_eq!(call.name, "inspect");
    let arguments = call.arguments.as_ref().unwrap().to_map();
    let expected = json!({"value": "1", "detailed": true, "tags": ["alerts"]});
    assert_eq!(serde_json::Value::from(arguments), expected);
}

#[test]
fn test_no_tool_route_filters_internal_answers() {
    let server = FakeTransport::new().reply(reply(json!({
        "urgent": noul(0.9), "__af_tool__.route": choice("none"),
    })));
    let tool = Tool::declaration("list_symbols", "List symbols", json!({}));
    let messages = vec![Message::user("No tool needed")];
    let answer = send(&client_of(&server), messages, with_tool(tool)).unwrap();
    let answers = answer.raw.get::<SystemOneResponse>().unwrap();
    assert!(answers.answers.keys().eq(["urgent"]));
    assert!(!answer.text().contains("__af_tool__"));
}

#[test]
fn test_sdk_errors_are_translated() {
    use ErrorKind::{ChatClient, ChatClientInvalidAuth, ChatClientInvalidRequest};
    for (status, kind) in [
        (401, ChatClientInvalidAuth),
        (403, ChatClientInvalidAuth),
        (400, ChatClientInvalidRequest),
        (404, ChatClientInvalidRequest),
        (422, ChatClientInvalidRequest),
        (429, ChatClient),
        (500, ChatClient),
    ] {
        let status = StatusCode::from_u16(status).unwrap();
        let error = error_of(HttpReply::status(status, "{}"));
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains(status.as_str()));
    }
    let lost = error_of(HttpReply::Fail(TransportErrorKind::Connect));
    assert_eq!(lost.kind(), ChatClient);
    let wrong = error_of(HttpReply::json(&body(json!({"urgent": {"type": "noul"}}))));
    assert_eq!(wrong.kind(), ErrorKind::ChatClientInvalidResponse);
    assert!(wrong.message().contains("answers.urgent"));
}
