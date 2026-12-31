//! A list of messages.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, Message, Role};
use serde_json::{Value, json};

use crate::requests::{assistant, prepare, types, user_text};

fn written(messages: Vec<Message>) -> Vec<Value> {
    prepare(messages, ChatOptions::default()).unwrap().messages
}

#[test]
fn test_prepare_messages_for_anthropic_with_system() {
    let system = Message::new(
        Role::SYSTEM,
        vec![Content::text("You are a helpful assistant.")],
    );
    let messages = written(vec![system, Message::user("Hello!")]);
    assert_eq!(messages, [user_text("Hello!")]);
}

#[test]
fn test_prepare_messages_for_anthropic_without_system() {
    let answer = assistant(vec![Content::text("Hi there!")]);
    let messages = written(vec![Message::user("Hello!"), answer]);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[2], json!({"role": "user", "content": "Continue"}));
}

#[test]
fn test_prepare_messages_for_anthropic_does_not_append_after_tool_use() {
    let call = Content::function_call("call_123", "get_weather", r#"{"location":"Seattle"}"#);
    let messages = written(vec![
        Message::user("What's the weather?"),
        assistant(vec![call]),
    ]);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[1]["content"][0]["type"], "tool_use");
}

#[test]
fn test_prepare_messages_for_anthropic_splits_assistant_embedded_tool_results() {
    let messages = written(vec![assistant(vec![
        Content::function_call("call_1", "first", "{}"),
        Content::function_result("call_1", "ok"),
        Content::function_call("call_2", "second", "{}"),
    ])]);
    let shape: Vec<_> = messages
        .iter()
        .map(|it| {
            (
                it["role"].as_str().unwrap(),
                types(it["content"].as_array().unwrap()),
            )
        })
        .collect();
    let expected = [
        ("assistant", vec!["tool_use"]),
        ("user", vec!["tool_result"]),
        ("assistant", vec!["tool_use"]),
    ];
    assert_eq!(shape, expected);
    assert_eq!(messages[1]["content"][0]["tool_use_id"], "call_1");
}

/// The same split in the body that goes to the service.
#[test]
fn test_prepare_options_splits_assistant_embedded_tool_results() {
    let calls = assistant(vec![
        Content::function_call("call_1", "first", "{}"),
        Content::function_result("call_1", "ok"),
        Content::function_call("call_2", "second", "{}"),
    ]);
    let messages = vec![Message::user("Run both tools."), calls];
    let body = prepare(messages, ChatOptions::default()).unwrap();
    let body = body.to_json().unwrap();
    let messages = body["messages"].as_array().unwrap();
    let roles: Vec<_> = messages
        .iter()
        .map(|it| it["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant"]);
    let blocks = messages.iter().skip(1);
    let blocks: Vec<_> = blocks
        .map(|it| types(it["content"].as_array().unwrap()))
        .collect();
    assert_eq!(blocks, [["tool_use"], ["tool_result"], ["tool_use"]]);
}
