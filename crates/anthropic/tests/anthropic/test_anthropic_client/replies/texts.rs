//! Whole answers, their texts, thoughts and calls, and why they ended.

use agent_framework_anthropic::response::AnswerContext;
use agent_framework_core::types::{ContentKind, FinishReason, MergeMode, Role};
use agent_framework_core::{ChatOptions, Delivery, ResponseFormat};
use serde_json::{Value, json};

use crate::answers::{
    around, content, contents, delta, full_block, only_message, open_block, read, start, stream,
    stream_blocks,
};
use crate::requests::{MODEL, Service, client_of, hello, message, open, send, streamed, whole};

fn hello_block() -> Value {
    json!([{"type": "text", "text": "Hello there!"}])
}

#[test]
fn test_process_message_basic() {
    let answer = read(
        &message(hello_block(), "end_turn"),
        &AnswerContext::default(),
    )
    .unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("msg_123"));
    assert_eq!(answer.model.as_deref(), Some(MODEL));
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    let usage = answer.usage_details.as_ref().unwrap();
    assert_eq!(usage.get("input_token_count"), Some(10));
    assert_eq!(usage.get("output_token_count"), Some(5));
    let [message] = answer.messages.as_slice() else {
        panic!("{answer:?}")
    };
    assert_eq!(message.role, Role::ASSISTANT);
    assert_eq!(message.message_id.as_deref(), Some("msg_123"));
    assert_eq!(message.contents.len(), 1);
    assert_eq!(message.contents[0].as_text(), Some("Hello there!"));
}

#[test]
fn test_process_message_with_dict_response_format() {
    let blocks = json!([{"type": "text", "text": "{\"greeting\": \"Hello\"}"}]);
    let service = Service::answers([message(blocks, "end_turn")]);
    let schema = json!({"type": "object", "properties": {"greeting": {"type": "string"}}});
    let options = ChatOptions {
        response_format: Some(ResponseFormat::Other(crate::requests::map(schema))),
        ..ChatOptions::default()
    };
    let answer = send(&client_of(&service), whole(hello(options))).unwrap();
    let value: Value = answer.parse().unwrap().unwrap();
    assert_eq!(value, json!({"greeting": "Hello"}));
}

fn weather_call(place: &str) -> Value {
    json!({"type": "tool_use", "id": "call_123", "name": "get_weather", "input": {"location": place}})
}

#[test]
fn test_process_message_with_tool_use() {
    let blocks = json!([weather_call("San Francisco")]);
    let answer = read(&message(blocks, "tool_use"), &AnswerContext::default()).unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    let contents = only_message(answer);
    let call = contents[0].as_function_call().unwrap();
    assert_eq!(
        (contents.len(), call.call_id.as_str(), call.name.as_str()),
        (1, "call_123", "get_weather")
    );
}

#[test]
fn test_process_message_finish_reason() {
    for (reason, expected) in [
        (Some("end_turn"), Some("stop")),
        (Some("stop_sequence"), Some("stop")),
        (Some("pause_turn"), Some("pause_turn")),
        (Some("max_tokens"), Some("length")),
        (Some("tool_use"), Some("tool_calls")),
        (Some("refusal"), Some("content_filter")),
        (
            Some("model_context_window_exceeded"),
            Some("model_context_window_exceeded"),
        ),
        (None, None),
    ] {
        let mut answer = message(hello_block(), "");
        answer["stop_reason"] = reason.into();
        let answer = read(&answer, &AnswerContext::default()).unwrap();
        let found = answer.finish_reason.as_ref().map(FinishReason::as_str);
        assert_eq!(found, expected);
    }
}

const OWN_REASON: &str = "model_context_window_exceeded";

#[test]
fn test_process_stream_event_preserves_unmapped_stop_reason() {
    let read = stream_blocks(&[], OWN_REASON);
    let reason = read.updates.last().unwrap().finish_reason.clone();
    assert_eq!(reason.unwrap().as_str(), OWN_REASON);
}

#[test]
fn test_process_stream_event_message_start_preserves_unmapped_stop_reason() {
    let mut first = start("msg_abc");
    first["message"]["stop_reason"] = OWN_REASON.into();
    let read = stream(&[first, json!({"type": "message_stop"})]);
    let reason = read.updates[0].finish_reason.clone();
    assert_eq!(reason.unwrap().as_str(), OWN_REASON);
}

#[test]
fn test_parse_contents_from_anthropic_text() {
    let content = content(json!({"type": "text", "text": "Hello!"}));
    assert_eq!(content.as_text(), Some("Hello!"));
}

#[test]
fn test_parse_contents_preserves_redacted_thinking() {
    let content = content(json!({"type": "redacted_thinking", "data": "opaque"}));
    let thought = content.as_reasoning().unwrap();
    assert_eq!(
        (&thought.text, thought.protected_data.as_deref()),
        (&None, Some("opaque"))
    );
    let own = &content.additional_properties["anthropic"];
    assert_eq!(own["reasoning_block"], "redacted_thinking");
}

#[test]
fn test_parse_contents_from_anthropic_tool_use() {
    let contents = contents(json!([weather_call("SF")]));
    let call = contents[0].as_function_call().unwrap();
    assert_eq!(
        (contents.len(), call.call_id.as_str(), call.name.as_str()),
        (1, "call_123", "get_weather")
    );
}

#[test]
fn test_streaming_content_uses_explicit_append_mode() {
    let text = delta(0, json!({"type": "text_delta", "text": "hello"}));
    let block = open_block(0, json!({"type": "text", "text": ""}));
    let parts = stream_blocks(&[block, text], "end_turn").parts();
    let last = parts.last().unwrap();
    assert_eq!(
        (last.as_text(), last.merge_mode),
        (Some("hello"), Some(MergeMode::Append))
    );
}

/// What the request says about a stream, when an open option says something about it too.
fn asked(delivery: Delivery, extra: Value) -> Value {
    let service = match delivery {
        Delivery::Streamed => Service::streams([around(&[], "end_turn")]),
        Delivery::Whole => Service::answers([message(hello_block(), "end_turn")]),
    };
    let request = hello(open(extra)).with_delivery(delivery);
    send(&client_of(&service), request).unwrap();
    let [sent] = <[_; 1]>::try_from(service.bodies()).unwrap();
    sent["stream"].clone()
}

#[test]
fn test_inner_get_response() {
    let service = Service::answers([message(
        json!([{"type": "text", "text": "Hello!"}]),
        "end_turn",
    )]);
    let answer = send(&client_of(&service), whole(hello(ChatOptions::default()))).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("msg_123"));
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn test_inner_get_response_ignores_options_stream_non_streaming() {
    assert_ne!(asked(Delivery::Whole, json!({"stream": true})), true);
}

#[test]
fn test_inner_get_response_ignores_options_stream_streaming() {
    assert_eq!(asked(Delivery::Streamed, json!({"stream": false})), true);
}

/// Python reads a stream with only the last event as an empty answer.
#[test]
fn test_inner_get_response_streaming() {
    let service = Service::streams([vec![json!({"type": "message_stop"})]]);
    let answer = send(
        &client_of(&service),
        streamed(hello(ChatOptions::default())),
    )
    .unwrap();
    assert!(answer.messages.is_empty() && answer.finish_reason.is_none());
}

#[test]
fn test_parse_thinking_block() {
    let content = content(json!({
        "type": "thinking", "thinking": "Let me think about this...", "signature": "sig_abc123",
    }));
    let thought = content.as_reasoning().unwrap();
    assert_eq!(thought.text.as_deref(), Some("Let me think about this..."));
    assert_eq!(thought.protected_data.as_deref(), Some("sig_abc123"));
}

fn thinking_part(part: Value) -> agent_framework_core::types::ReasoningContent {
    let block = open_block(
        0,
        json!({"type": "thinking", "thinking": "", "signature": ""}),
    );
    let parts = stream_blocks(&[block, delta(0, part)], "end_turn").parts();
    assert_eq!(parts.len(), 2);
    parts[1].as_reasoning().unwrap().clone()
}

#[test]
fn test_parse_thinking_delta_block() {
    let part = thinking_part(json!({"type": "thinking_delta", "thinking": "more thinking..."}));
    assert_eq!(
        (part.text.as_deref(), part.protected_data),
        (Some("more thinking..."), None)
    );
}

#[test]
fn test_parse_signature_delta_block() {
    let part = thinking_part(json!({"type": "signature_delta", "signature": "sig_xyz789"}));
    assert_eq!(
        (part.text, part.protected_data.as_deref()),
        (None, Some("sig_xyz789"))
    );
}

/// Python also reads the block as an open tool call when the name says it.
#[test]
fn test_parse_contents_code_execution_tool() {
    let content = content(json!({
        "type": "tool_use", "id": "call_456", "name": "code_execution_tool", "input": "print('hello')",
    }));
    let ContentKind::CodeInterpreterCall(call) = &content.kind else {
        panic!("{content:?}")
    };
    let inputs = call.inputs.as_ref().unwrap();
    assert_eq!(inputs[0].as_text(), Some("print('hello')"));
}

#[test]
fn test_parse_contents_mcp_tool_use() {
    let content = content(json!({
        "type": "mcp_tool_use", "id": "call_123", "name": "test_tool", "server_name": "docs",
        "input": {"arg": "value"},
    }));
    let ContentKind::McpCall(call) = &content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(
        (call.call_id.as_str(), call.tool_name.as_str()),
        ("call_123", "test_tool")
    );
}

#[test]
fn test_process_stream_event_message_stop() {
    let without = stream(&[
        start("msg_1"),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
    ]);
    let with = stream_blocks(&[], "end_turn");
    assert_eq!(with.updates.len(), without.updates.len());
}

#[test]
fn test_process_stream_event_simple() {
    let read = stream(&[json!({"type": "message_stop"})]);
    assert_eq!(read.updates.len(), 0);
}

#[test]
fn test_process_stream_event_message_start_sets_assistant_role() {
    let read = stream_blocks(
        &full_block(0, json!({"type": "text", "text": "a"})),
        "end_turn",
    );
    assert_eq!(read.updates[0].role, Some(Role::ASSISTANT));
}
