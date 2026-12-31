//! Calls of one answer that come as several messages, for example from a history with one message for each item.

use agent_framework_core::types::{Content, ContentKind, Message, ReasoningContent};
use agent_framework_core::{ChatOptions, ChatRequest};
use agent_framework_openai::completions::ReasoningField;
use serde_json::{Value, json};

use crate::completions::{client, client_with, written};
use crate::requests::assistant;

fn call(id: &str) -> Content {
    Content::function_call(id, "look", "{}")
}

fn result(id: &str) -> Message {
    Message::tool(vec![Content::function_result(id, format!("found {id}"))])
}

/// The call in the form of the service.
fn sent_call(id: &str) -> Value {
    json!({"id": id, "type": "function", "function": {"name": "look", "arguments": "{}"}})
}

fn sent_result(id: &str) -> Value {
    json!({"role": "tool", "tool_call_id": id, "content": format!("found {id}")})
}

fn sent(messages: &[Message]) -> Vec<Value> {
    written(&client(), messages)
}

#[test]
fn calls_in_several_messages_go_out_as_one() {
    let messages = [
        Message::user("Look."),
        assistant(vec![call("a")]),
        assistant(vec![call("b"), call("c")]),
        result("a"),
        result("b"),
        result("c"),
        Message::assistant("Done."),
    ];
    let calls = ["a", "b", "c"].map(sent_call);
    assert_eq!(
        sent(&messages),
        [
            json!({"role": "user", "content": "Look."}),
            json!({"role": "assistant", "tool_calls": calls}),
            sent_result("a"),
            sent_result("b"),
            sent_result("c"),
            json!({"role": "assistant", "content": "Done."}),
        ]
    );
}

#[test]
fn a_text_between_the_calls_goes_into_their_message() {
    let messages = [
        assistant(vec![Content::text("First."), call("a")]),
        Message::assistant("Second."),
        assistant(vec![call("b")]),
        result("a"),
        result("b"),
    ];
    let calls = ["a", "b"].map(sent_call);
    assert_eq!(
        sent(&messages),
        [
            json!({"role": "assistant", "content": "First.\nSecond.", "tool_calls": calls}),
            sent_result("a"),
            sent_result("b"),
        ]
    );
}

/// Only an open call needs the result directly behind it. Everything else stays as it is.
#[test]
fn other_messages_of_the_model_stay_apart() {
    let messages = [
        Message::assistant("One."),
        Message::assistant("Two."),
        assistant(vec![call("a")]),
        result("a"),
        assistant(vec![call("b")]),
        result("b"),
        Message::assistant("Three."),
        Message::assistant("Four."),
    ];
    assert_eq!(
        sent(&messages),
        [
            json!({"role": "assistant", "content": "One."}),
            json!({"role": "assistant", "content": "Two."}),
            json!({"role": "assistant", "tool_calls": [sent_call("a")]}),
            sent_result("a"),
            json!({"role": "assistant", "tool_calls": [sent_call("b")]}),
            sent_result("b"),
            json!({"role": "assistant", "content": "Three."}),
            json!({"role": "assistant", "content": "Four."}),
        ]
    );
}

/// Some services refuse a turn with a call when its reasoning is missing.
#[test]
fn the_reasoning_of_each_message_stays() {
    let messages = [
        assistant(vec![Content::reasoning("I need a."), call("a")]),
        assistant(vec![Content::reasoning("And b."), call("b")]),
        result("a"),
        result("b"),
    ];
    let written = written(&client_with(ReasoningField("reasoning_content")), &messages);
    assert_eq!(written.len(), 3);
    assert_eq!(written[0]["reasoning_content"], "I need a.\nAnd b.");
    assert_eq!(written[0]["tool_calls"], json!(["a", "b"].map(sent_call)));

    let detail = |text: &str| json!([{"type": "reasoning.text", "text": text}]);
    let thought = |text: &str| {
        Content::new(ContentKind::Reasoning(ReasoningContent {
            protected_data: Some(detail(text).to_string()),
            ..ReasoningContent::default()
        }))
    };
    let messages = [
        assistant(vec![thought("one"), call("a")]),
        assistant(vec![thought("two"), call("b")]),
        result("a"),
        result("b"),
    ];
    let first = &sent(&messages)[0];
    let both = json!([detail("one")[0], detail("two")[0]]);
    assert_eq!(first["reasoning_details"], both);
}

/// The request of the next turn starts with the same bytes, so the cache of the service finds it.
#[test]
fn a_longer_conversation_keeps_its_start() {
    let mut messages = vec![
        Message::user("Look."),
        assistant(vec![call("a")]),
        assistant(vec![call("b")]),
        result("a"),
        result("b"),
    ];
    let prepare = |messages: &[Message]| {
        let request = ChatRequest::new(messages.to_vec(), ChatOptions::default());
        client().prepare(&request).unwrap().messages
    };
    let before = prepare(&messages);
    messages.extend([Message::assistant("Done."), Message::user("Again.")]);
    assert_eq!(prepare(&messages)[..before.len()], before);
}
