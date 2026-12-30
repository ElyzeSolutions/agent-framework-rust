//! Calls of functions. Some run in the program, and others ran at the service already.

use agent_framework_core::types::{Arguments, Content, FunctionCall};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, contents, delta, done, only, only_message, read, stream, stream_with, update,
    with_local_shell,
};

fn call(content: &Content) -> &FunctionCall {
    content.as_function_call().unwrap()
}

fn text(arguments: &str) -> Arguments {
    Arguments::Text(arguments.into())
}

fn weather_call() -> Value {
    json!({
        "type": "function_call",
        "id": "fc_456",
        "call_id": "call_123",
        "name": "get_weather",
        "arguments": r#"{"location": "Seattle"}"#,
        "status": "completed",
    })
}

#[test]
fn test_response_content_creation_with_function_call() {
    let contents = contents(json!([weather_call()]));
    let call = call(only(&contents));
    assert_eq!(call.call_id, "call_123");
    assert_eq!(call.name, "get_weather");
    assert_eq!(call.arguments, Some(text(r#"{"location": "Seattle"}"#)));
    assert!(!call.informational_only);
}

#[test]
fn test_response_function_call_named_local_shell_is_informational() {
    let item = json!({
        "type": "function_call",
        "id": "fc_456",
        "call_id": "call_123",
        "name": "local_shell",
        "arguments": r#"{"command": "echo blocked"}"#,
        "status": "completed",
    });
    let answer = read(&answer(json!([item])), &with_local_shell()).unwrap();
    let contents = only_message(answer);
    let call = call(only(&contents));
    assert_eq!(call.name, "local_shell");
    assert!(call.informational_only);
}

fn custom_call() -> Value {
    json!({
        "type": "custom_tool_call",
        "id": "ctc_456",
        "call_id": "call_123",
        "name": "code_exec",
        "input": "print('hello')",
        "namespace": null,
    })
}

#[test]
fn test_parse_response_from_openai_with_custom_tool_call_is_informational_only() {
    let contents = contents(json!([custom_call()]));
    let call = call(only(&contents));
    assert_eq!(call.call_id, "call_123");
    assert_eq!(call.name, "code_exec");
    assert_eq!(call.arguments, Some(text("print('hello')")));
    assert!(call.informational_only);
}

#[test]
fn test_parse_response_from_openai_with_tool_search_call_is_informational_only() {
    let contents = contents(json!([{
        "type": "tool_search_call",
        "id": "ts_456",
        "call_id": "call_123",
        "arguments": {"query": "weather tools"},
        "status": "completed",
        "execution": "server",
        "created_by": null,
    }]));
    let call = call(only(&contents));
    assert_eq!(call.call_id, "call_123");
    assert_eq!(call.name, "tool_search");
    let Some(Arguments::Map(arguments)) = &call.arguments else {
        panic!("{call:?}")
    };
    assert_eq!(arguments["query"], "weather tools");
    assert!(call.informational_only);
}

#[test]
fn test_parse_chunk_from_openai_function_call_is_actionable() {
    let read = stream(&[
        added(&json!({"type": "function_call", "call_id": "call_123", "name": "get_weather"})),
        delta(
            "function_call_arguments",
            "fc_456",
            r#"{"location": "Seattle"}"#,
        ),
    ]);
    assert!(read.updates[0].contents.is_empty());
    let call = call(only(&read.updates[1].contents));
    assert_eq!((&*call.call_id, &*call.name), ("call_123", "get_weather"));
    assert!(!call.informational_only);
}

#[test]
fn test_parse_chunk_function_call_named_local_shell_is_informational() {
    let events = [
        added(&json!({"type": "function_call", "call_id": "call_123", "name": "local_shell"})),
        delta(
            "function_call_arguments",
            "fc_456",
            r#"{"command": "echo blocked"}"#,
        ),
    ];
    let read = stream_with(&events, with_local_shell());
    assert!(call(only(&read.updates[1].contents)).informational_only);
}

#[test]
fn test_parse_chunk_from_openai_custom_tool_call_done_is_informational_only() {
    let update = update(done(&custom_call()));
    let call = call(only(&update.contents));
    assert_eq!(call.name, "code_exec");
    assert!(call.informational_only);
}

#[test]
fn test_parse_response_from_openai_function_call_includes_status() {
    let contents = contents(json!([weather_call()]));
    let content = only(&contents);
    let call = call(content);
    assert_eq!(call.call_id, "call_123");
    assert_eq!(call.name, "get_weather");
    assert_eq!(call.arguments, Some(text(r#"{"location": "Seattle"}"#)));
    assert_eq!(content.additional_properties["status"], "completed");
    assert_eq!(content.additional_properties["fc_id"], "fc_456");
    assert_eq!(content.raw.get::<Value>(), Some(&weather_call()));
}
