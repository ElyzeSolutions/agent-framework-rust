//! Calls of the program's functions, their ids and their results.

use agent_framework_core::ChatRequest;
use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{Content, FunctionResult, Message, Role, ToolOutput};
use serde_json::{Value, json};

use crate::requests::{assistant, body, only, part, stateless};

fn search(id: &str, arguments: &str) -> Content {
    Content::function_call(id, "search_hotels", arguments)
}

/// The ids of all calls.
fn ids(input: &[Value]) -> Vec<&str> {
    let calls = only(input, "function_call").into_iter();
    calls.map(|call| call["id"].as_str().unwrap()).collect()
}

#[test]
fn test_chat_message_parsing_with_function_calls() {
    let call = Content::function_call("test-call-id", "test_function", r#"{"param": "value"}"#);
    let result = Content::function_result("test-call-id", "Function executed successfully");
    let input = stateless(&[
        Message::user("Call a function"),
        assistant(vec![call.with_property("fc_id", "test-fc-id")]),
        Message::tool(vec![result]),
    ]);
    assert_eq!(
        json!(input),
        json!([
            {
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": "Call a function"}],
            },
            {
                "call_id": "test-call-id",
                "id": "fc_test-fc-id",
                "type": "function_call",
                "name": "test_function",
                "arguments": r#"{"param": "value"}"#,
            },
            {
                "call_id": "test-call-id",
                "type": "function_call_output",
                "output": "Function executed successfully",
            },
        ])
    );
}

/// The provider of the history marks its messages with their origin, also after the session was saved and loaded.
#[test]
fn test_prepare_messages_for_openai_does_not_replay_fc_id_when_loaded_from_history() {
    let call = search("call_1", r#"{"city": "Paris"}"#)
        .with_property("fc_id", "fc_provider123")
        .with_property("status", "completed");
    let kept = vec![
        assistant(vec![call]),
        Message::tool(vec![Content::function_result(
            "call_1",
            "Found 3 hotels in Paris",
        )]),
    ];
    assert_eq!(ids(&stateless(&kept)), ["fc_provider123"]);

    let saved = serde_json::to_string(&kept).unwrap();
    let restored: Vec<Message> = serde_json::from_str(&saved).unwrap();
    for messages in [kept, restored] {
        let call = &messages[0].contents[0];
        assert_eq!(call.additional_properties["fc_id"], "fc_provider123");
        let history = |message| Entry::new(message, Origin::History("memory".into()));
        let mut entries: Vec<_> = messages.into_iter().map(history).collect();
        entries.push(Entry::new(
            Message::user("Book the cheapest one"),
            Origin::Input,
        ));
        let list = crate::requests::entries(entries);
        let sent = body(&ChatRequest::new(list, <_>::default()));
        assert_eq!(ids(&crate::requests::list(&sent["input"])), ["fc_call_1"]);
    }
}

#[test]
fn test_prepare_messages_for_openai_keeps_live_fc_id_separate_from_replayed_history() {
    let source = json!({"source_id": "history", "source_type": "InMemoryHistoryProvider"});
    let old = search("call_1", r#"{"city": "Paris"}"#).with_property("fc_id", "fc_history123");
    let live = search("call_1", r#"{"city": "London"}"#).with_property("fc_id", "fc_live123");
    let input = stateless(&[
        assistant(vec![old]).with_property("_attribution", source),
        assistant(vec![live]),
    ]);
    assert_eq!(ids(&input), ["fc_call_1", "fc_live123"]);
}

#[test]
fn test_prepare_messages_for_openai_filters_empty_fc_id() {
    let flights = Content::function_call("call_valid", "search_flights", r#"{"from": "NYC"}"#);
    let input = stateless(&[
        Message::user("check hotels"),
        assistant(vec![
            search("call_empty", r#"{"city": "Paris"}"#).with_property("fc_id", ""),
        ]),
        assistant(vec![flights.with_property("fc_id", "fc_valid123")]),
    ]);
    assert_eq!(ids(&input), ["fc_call_empty", "fc_valid123"]);
}

#[test]
fn test_prepare_messages_for_openai_filters_none_fc_id() {
    let call = search("call_none", "{}").with_property("fc_id", Value::Null);
    assert_eq!(ids(&stateless(&[assistant(vec![call])])), ["fc_call_none"]);
}

#[test]
fn test_prepare_content_for_openai_function_result_with_rich_items() {
    let image = Content::data(b"image_bytes", "image/png");
    let output = ToolOutput::from(vec![Content::text("Result text"), image]);
    let sent = part(Role::USER, Content::function_result("call_rich", output)).unwrap();
    assert_eq!(sent["type"], "function_call_output");
    assert_eq!(sent["call_id"], "call_rich");
    let output = sent["output"].as_array().unwrap();
    assert_eq!(output.len(), 2);
    assert_eq!(
        output[0],
        json!({"type": "input_text", "text": "Result text"})
    );
    assert_eq!(output[1]["type"], "input_image");
}

fn output_of(result: Value) -> Value {
    let result = FunctionResult {
        call_id: "call_falsey".into(),
        result: Some(result),
        ..FunctionResult::default()
    };
    part(Role::USER, result.into()).unwrap()["output"].clone()
}

#[test]
fn test_prepare_content_for_openai_preserves_supported_function_output() {
    let parts = json!([{"type": "input_text", "text": "result"}]);
    for output in [json!(""), json!([]), parts] {
        assert_eq!(output_of(output.clone()), output);
    }
}

#[test]
fn test_prepare_content_for_openai_normalizes_unsupported_falsey_function_output() {
    for (output, expected) in [(json!(false), "false"), (json!(0), "0"), (json!({}), "{}")] {
        assert_eq!(output_of(output), expected);
    }
}

#[test]
fn test_prepare_content_for_openai_function_result_without_items() {
    let sent = part(
        Role::USER,
        Content::function_result("call_plain", "Simple result"),
    );
    assert_eq!(
        sent.unwrap(),
        json!({"type": "function_call_output", "call_id": "call_plain", "output": "Simple result"})
    );
}
