//! What the model thought.

use agent_framework_core::types::{Content, ReasoningContent};
use serde_json::{Value, from_str, json};

use crate::completions::{delta, message, update, write_one};
use crate::requests::assistant;

/// A reasoning that only the service can read.
fn protected(details: &Value) -> Content {
    Content::from(ReasoningContent {
        protected_data: Some(details.to_string()),
        ..ReasoningContent::default()
    })
}

fn assert_text_and_details(contents: &[Content], text: &str, details: &Value) {
    let [first, second] = contents else {
        panic!("{contents:?}")
    };
    assert_eq!(first.as_text(), Some(text));
    let data = &second.as_reasoning().unwrap().protected_data;
    assert_eq!(&from_str::<Value>(data.as_ref().unwrap()).unwrap(), details);
}

#[test]
fn test_parse_text_reasoning_content_from_response() {
    let details = json!({
        "effort": "high",
        "summary": "Analyzed the problem carefully",
        "content": [{"type": "reasoning_text", "text": "Step-by-step thinking..."}],
    });
    let message = message(json!({
        "role": "assistant",
        "content": "The answer is 42.",
        "reasoning_details": details,
    }));
    assert_text_and_details(&message.contents, "The answer is 42.", &details);
}

#[test]
fn test_parse_text_reasoning_content_from_streaming_chunk() {
    let details = json!({"type": "reasoning", "content": "Analyzing the question..."});
    let update = update(delta(json!({
        "role": "assistant",
        "content": "Partial answer",
        "reasoning_details": details,
    })));
    assert_text_and_details(&update.contents, "Partial answer", &details);
}

#[test]
fn test_prepare_message_with_text_reasoning_content() {
    let details = json!({"effort": "medium", "summary": "Quick analysis"});
    let sent = write_one(assistant(vec![
        Content::text("The answer is 42."),
        protected(&details),
    ]));
    assert_eq!(
        sent,
        json!({"role": "assistant", "content": "The answer is 42.", "reasoning_details": details})
    );
}

#[test]
fn test_prepare_message_with_unprotected_text_reasoning_content() {
    let reasoning = Content::from(ReasoningContent {
        id: Some("rs_abc123".into()),
        text: Some("Foundry summary".into()),
        ..ReasoningContent::default()
    });
    assert_eq!(
        write_one(assistant(vec![reasoning])),
        json!({"role": "assistant", "content": "Foundry summary"})
    );
}

#[test]
fn test_prepare_message_with_only_text_reasoning_content() {
    let details = json!({"effort": "high", "summary": "Deep analysis of the problem"});
    assert_eq!(
        write_one(assistant(vec![protected(&details)])),
        json!({"role": "assistant", "content": "", "reasoning_details": details})
    );
}

#[test]
fn test_prepare_message_with_text_reasoning_before_text() {
    let details = json!({"effort": "medium", "summary": "Quick analysis"});
    let sent = write_one(assistant(vec![
        protected(&details),
        Content::text("The answer is 42."),
    ]));
    assert_eq!(
        sent,
        json!({"role": "assistant", "content": "The answer is 42.", "reasoning_details": details})
    );
}

fn weather(city: &str) -> (Content, Value) {
    let arguments = json!({"city": city}).to_string();
    let sent = json!({
        "id": "call_abc",
        "type": "function",
        "function": {"name": "get_weather", "arguments": arguments},
    });
    let call = Content::function_call("call_abc", "get_weather", arguments);
    (call, sent)
}

#[test]
fn test_prepare_message_with_text_reasoning_before_function_call() {
    let details = json!({"effort": "medium", "summary": "Deciding to call a function"});
    let (call, sent) = weather("Seattle");
    assert_eq!(
        write_one(assistant(vec![protected(&details), call])),
        json!({"role": "assistant", "tool_calls": [sent], "reasoning_details": details})
    );
}

#[test]
fn test_prepare_message_with_text_and_function_call_keeps_single_assistant_message() {
    let details = json!({"effort": "medium", "summary": "Deciding to call a function"});
    let (call, sent) = weather("NYC");
    let text = "I'll check the weather in New York City for you.";
    let message = assistant(vec![Content::text(text), call, protected(&details)]);
    assert_eq!(
        write_one(message),
        json!({
            "role": "assistant",
            "content": text,
            "tool_calls": [sent],
            "reasoning_details": details,
        })
    );
}
