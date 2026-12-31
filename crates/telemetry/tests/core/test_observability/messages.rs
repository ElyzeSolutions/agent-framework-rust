//! Messages as attributes and as events.

use std::time::Duration;

use agent_framework_core::telemetry::{MessageEvent, names};
use agent_framework_core::types::{Content, FinishReason, JsonMap, Message, Raw, Role};
use serde_json::{Value, json};

use super::{BASELINE, Probe, SENSITIVE, answer, client, model, run, span_of, test_model};

/// The JSON of one part of a message.
async fn part(content: Value) -> Value {
    let content: Content = serde_json::from_value(content).unwrap();
    let message = Message::new(Role::USER, vec![content]);
    let (_probe, span) = span_of(vec![message], None).await;
    span.json(names::INPUT_MESSAGES).unwrap()[0]["parts"][0].clone()
}

/// The names and the bodies of the events for a request.
async fn events(messages: Vec<Message>, instructions: Option<&str>) -> Vec<(&'static str, Value)> {
    let (probe, _span) = span_of(messages, instructions).await;
    named(probe.recording.messages())
}

fn named(events: Vec<MessageEvent>) -> Vec<(&'static str, Value)> {
    let events = events.into_iter();
    events.map(|event| (event.name, event.body)).collect()
}

#[tokio::test]
async fn test_role_event_map() {
    let assistant = Message::assistant("a");
    let result = Content::function_result("call_1", "done");
    let tool = Message::new(Role::TOOL, vec![result]);
    let messages = vec![Message::system("s"), Message::user("u"), assistant, tool];
    let names: Vec<_> = events(messages, None).await;
    let names: Vec<_> = names.into_iter().map(|(name, _)| name).collect();
    let expected = [
        "gen_ai.system.message",
        "gen_ai.user.message",
        "gen_ai.assistant.message",
        "gen_ai.tool.message",
    ];
    assert_eq!(names, expected);
}

#[tokio::test]
async fn test_to_otel_part_text() {
    let part = part(json!({"type": "text", "text": "Hello world"})).await;
    assert_eq!(part, json!({"type": "text", "content": "Hello world"}));
}

#[tokio::test]
async fn test_to_otel_part_text_reasoning() {
    let text = "Thinking about this...";
    let part = part(json!({"type": "text_reasoning", "text": text})).await;
    assert_eq!(part, json!({"type": "reasoning", "content": text}));
}

#[tokio::test]
async fn test_to_otel_part_uri() {
    let uri = "https://example.com/image.png";
    let part = part(json!({"type": "uri", "uri": uri, "media_type": "image/png"})).await;
    let expected =
        json!({"type": "uri", "uri": uri, "mime_type": "image/png", "modality": "image"});
    assert_eq!(part, expected);
}

#[tokio::test]
async fn test_to_otel_part_uri_no_media_type() {
    let uri = "https://example.com/file";
    let part = part(json!({"type": "uri", "uri": uri})).await;
    let expected = json!({"type": "uri", "uri": uri, "mime_type": null, "modality": null});
    assert_eq!(part, expected);
}

#[tokio::test]
async fn test_to_otel_part_data() {
    let uri = "data:application/octet-stream;base64,YmluYXJ5IGRhdGE=";
    let media_type = "application/octet-stream";
    let part = part(json!({"type": "data", "uri": uri, "media_type": media_type})).await;
    assert_eq!(part["type"], "blob");
    assert_eq!(part["mime_type"], media_type);
    assert_eq!(part["modality"], "application");
    assert_eq!(part["content"], "YmluYXJ5IGRhdGE=");
}

#[tokio::test]
async fn test_to_otel_part_function_call() {
    let arguments = r#"{"arg1": "value1"}"#;
    let call = Content::function_call("call_123", "test_function", arguments);
    let part = part(Value::Object(call.to_json())).await;
    let expected = json!({
        "type": "tool_call",
        "id": "call_123",
        "name": "test_function",
        "arguments": arguments,
    });
    assert_eq!(part, expected);
}

#[tokio::test]
async fn test_to_otel_part_function_result() {
    let result = Content::function_result("call_123", "Success");
    let part = part(Value::Object(result.to_json())).await;
    let expected = json!({"type": "tool_call_response", "id": "call_123", "response": "Success"});
    assert_eq!(part, expected);
}

#[tokio::test]
async fn test_to_otel_part_generic() {
    let part = part(json!({"type": "annotations", "text": "some text"})).await;
    assert_eq!(part["type"], "annotations");
}

#[tokio::test]
async fn test_to_otel_v1_36_user_message_body() {
    let contents = vec![Content::text("Hello"), Content::text("world")];
    let events = events(vec![Message::new(Role::USER, contents)], None).await;
    let expected = ("gen_ai.user.message", json!({"content": "Hello world"}));
    assert_eq!(events, [expected]);
}

#[tokio::test]
async fn test_to_otel_v1_36_assistant_tool_call_body() {
    let arguments = r#"{"city":"Paris"}"#;
    let call = Content::function_call("call_123", "get_weather", arguments);
    let events = events(vec![Message::new(Role::ASSISTANT, vec![call])], None).await;
    let function = json!({"name": "get_weather", "arguments": arguments});
    let call = json!({"id": "call_123", "type": "function", "function": function});
    let expected = ("gen_ai.assistant.message", json!({"tool_calls": [call]}));
    assert_eq!(events, [expected]);
}

#[tokio::test]
async fn test_to_otel_v1_36_tool_results_emit_one_event_per_call() {
    let results = vec![
        Content::function_result("call_1", "first"),
        Content::function_result("call_2", r#"{"value": 2}"#),
    ];
    let events = events(vec![Message::new(Role::TOOL, results)], None).await;
    let name = "gen_ai.tool.message";
    let first = json!({"id": "call_1", "content": "first"});
    let second = json!({"id": "call_2", "content": r#"{"value": 2}"#});
    assert_eq!(events, [(name, first), (name, second)]);
}

#[tokio::test]
async fn test_to_otel_v1_36_tool_message_without_call_id_is_skipped() {
    let lost = Message::new(Role::TOOL, vec![Content::text("Uncorrelated result")]);
    assert_eq!(events(vec![lost], None).await, []);
}

/// The events of an answer with these messages and this reason.
async fn choices(messages: Vec<Message>, reason: &'static str) -> Vec<Value> {
    let probe = Probe::new(BASELINE);
    let mut response = answer("");
    response.messages = messages;
    response.finish_reason = Some(FinishReason::from(reason));
    probe.span(client(response), test_model(), false).await;
    let events = named(probe.recording.messages()).into_iter();
    let choices = events.filter(|(name, _)| *name == "gen_ai.choice");
    choices.map(|(_, body)| body).collect()
}

#[tokio::test]
async fn test_to_otel_v1_36_choice_body() {
    let messages = vec![Message::assistant("First"), Message::assistant("Done")];
    let bodies = choices(messages, "tool_calls").await;
    let message = json!({"content": "Done"});
    let expected = json!({"index": 1, "finish_reason": "tool_calls", "message": message});
    assert_eq!(bodies[1], expected);
}

#[tokio::test]
async fn test_capture_messages_baseline_semconv_emits_one_event_per_choice() {
    let messages = vec![Message::assistant("First"), Message::assistant("Second")];
    let body = |index: u8, text: &str| {
        let message = json!({"content": text});
        json!({"index": index, "finish_reason": "tool_calls", "message": message})
    };
    let expected = [body(0, "First"), body(1, "Second")];
    assert_eq!(choices(messages, "tool_calls").await, expected);
}

#[tokio::test]
async fn test_chat_client_choice_event_uses_raw_representation_finish_reason() {
    let probe = Probe::new(SENSITIVE);
    let mut response = answer("Hello");
    response.raw = Raw::new(json!({"finish_reason": "stop"}));
    probe.span(client(response), test_model(), false).await;
    let events = named(probe.recording.messages());
    assert_eq!(events[1].0, "gen_ai.choice");
    assert_eq!(events[1].1["finish_reason"], "stop");
}

#[tokio::test]
async fn test_chat_client_ignores_non_string_raw_representation_finish_reason() {
    let probe = Probe::new(SENSITIVE);
    let mut response = answer("Hello");
    response.raw = Raw::new(json!({"finish_reason": {"not": "a text"}}));
    let span = probe.span(client(response), test_model(), false).await;
    assert_eq!(span.get(names::FINISH_REASONS), None);
    let events = named(probe.recording.messages());
    assert!(events.iter().all(|(name, _)| *name != "gen_ai.choice"));
}

#[tokio::test]
async fn test_capture_messages_with_finish_reason() {
    let probe = Probe::new(SENSITIVE);
    let mut response = answer("Done");
    response.finish_reason = Some(FinishReason::STOP);
    let span = probe.span(client(response), test_model(), false).await;
    let output = span.json(names::OUTPUT_MESSAGES).unwrap();
    assert_eq!(output[0]["finish_reason"], "stop");
}

#[tokio::test]
async fn test_capture_messages_preserves_custom_finish_reason() {
    let probe = Probe::new(SENSITIVE);
    let mut response = answer("Done");
    response.finish_reason = Some(FinishReason::from("guardrail"));
    let span = probe.span(client(response), test_model(), false).await;
    let events = named(probe.recording.messages());
    assert_eq!(events[1].1["finish_reason"], "guardrail");
    let output = span.json(names::OUTPUT_MESSAGES).unwrap();
    assert_eq!(output[0]["finish_reason"], "guardrail");
}

#[tokio::test]
async fn test_capture_messages_baseline_semconv_emits_events_only() {
    let probe = Probe::new(BASELINE);
    let span = probe.span(model(), test_model(), false).await;
    assert_eq!(span.get(names::INPUT_MESSAGES), None);
    let events = probe.recording.messages();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "gen_ai.user.message");
    assert_eq!(events[0].body, json!({"content": "Test message"}));
    assert_eq!(events[0].provider, "test_provider");
}

#[tokio::test]
async fn test_capture_messages_latest_experimental_emits_span_attribute_only_when_events_disabled()
{
    let probe = Probe::new(&[
        ("ENABLE_SENSITIVE_DATA", "true"),
        ("ENABLE_MESSAGE_EVENTS", "false"),
        (
            "OTEL_SEMCONV_STABILITY_OPT_IN",
            "gen_ai_latest_experimental",
        ),
    ]);
    let span = probe.span(model(), test_model(), false).await;
    let input = span.json(names::INPUT_MESSAGES).unwrap();
    assert_eq!(input[0]["role"], "user");
    assert!(probe.recording.messages().is_empty());
}

#[tokio::test]
async fn test_capture_messages_defaults_emit_both_events_and_span_attribute() {
    let (probe, span) = span_of(vec![Message::user("Test")], None).await;
    let input = span.json(names::INPUT_MESSAGES).unwrap();
    assert_eq!(input[0]["role"], "user");
    let events = named(probe.recording.messages());
    assert_eq!(
        events,
        [("gen_ai.user.message", json!({"content": "Test"}))]
    );
}

#[tokio::test]
async fn test_capture_messages_with_prepared_request_info_function_call_arguments() {
    let data = json!({"target_agent": "helper", "reason": "overflow"});
    let arguments: JsonMap =
        serde_json::from_value(json!({"request_id": "call_dc", "data": data})).unwrap();
    let call = Content::function_call("call_dc", "request_info", arguments);
    let (_probe, span) = span_of(vec![Message::new(Role::ASSISTANT, vec![call])], None).await;
    let part = &span.json(names::INPUT_MESSAGES).unwrap()[0]["parts"][0];
    assert_eq!(part["type"], "tool_call");
    assert_eq!(part["arguments"]["data"], data);
}

#[tokio::test]
async fn test_capture_messages_emits_framework_instructions_separately_from_history() {
    let rule = "Framework system instruction";
    let events = events(vec![Message::user("Test")], Some(rule)).await;
    let expected = [
        ("gen_ai.system.message", json!({"content": rule})),
        ("gen_ai.user.message", json!({"content": "Test"})),
    ];
    assert_eq!(events, expected);
}

#[tokio::test]
async fn test_capture_messages_preserves_framework_instructions_and_system_history() {
    let rule = "Framework system instruction";
    let old = "Original system message";
    let messages = vec![Message::system(old), Message::user("Test")];
    let events = events(messages, Some(rule)).await;
    let expected = [
        ("gen_ai.system.message", json!({"content": rule})),
        ("gen_ai.system.message", json!({"content": old})),
        ("gen_ai.user.message", json!({"content": "Test"})),
    ];
    assert_eq!(events, expected);
}

/// The clock is read once: the time between two events is exact.
#[tokio::test]
async fn test_capture_messages_reads_time_once_then_steps_per_event() {
    let (probe, _span) = span_of(vec![Message::user("Test")], Some("Be kind")).await;
    let events = probe.recording.messages();
    let step = events[1].time.duration_since(events[0].time);
    assert_eq!(step.unwrap(), Duration::from_micros(1));
}

#[tokio::test]
async fn test_capture_messages_stepped_timestamps_preserve_order_when_clock_collapses() {
    let messages = ["First", "Second", "Third"].map(Message::user);
    let (probe, _span) = span_of(messages.into(), Some("Be kind")).await;
    let times: Vec<_> = probe.recording.messages();
    let times: Vec<_> = times.into_iter().map(|event| event.time).collect();
    assert_eq!(times.len(), 4);
    assert!(times.is_sorted_by(|first, second| first < second));
}

#[tokio::test]
async fn test_capture_messages_preserves_non_ascii_characters() {
    let japanese = "こんにちは世界";
    let probe = Probe::new(SENSITIVE);
    let request = probe.request_with(vec![Message::user(japanese)], test_model(), false);
    run(client(answer(japanese)), request).await.unwrap();
    let span = probe.chat();
    for name in [names::INPUT_MESSAGES, names::OUTPUT_MESSAGES] {
        let raw = span.get(name).unwrap();
        assert!(raw.contains(japanese));
        assert!(!raw.contains("\\u"));
        let messages = span.json(name).unwrap();
        assert_eq!(messages[0]["parts"][0]["content"], japanese);
    }
}
