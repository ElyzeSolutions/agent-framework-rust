//! Instructions on the span of a request.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::Message;
use agent_framework_core::{ChatOptions, Instructions};
use agent_framework_testkit::SpanRecord;
use serde_json::{Value, json};

use super::{BASELINE, Probe, SENSITIVE, model, span_of, test_model};

/// The texts of the instructions on the span of a request.
async fn recorded(instructions: impl Into<Option<Instructions>>) -> Option<Vec<String>> {
    let probe = Probe::new(SENSITIVE);
    texts(&probe.span(model(), with(instructions), false).await)
}

fn with(instructions: impl Into<Option<Instructions>>) -> ChatOptions {
    ChatOptions {
        instructions: instructions.into(),
        ..test_model()
    }
}

fn text(text: &str) -> Instructions {
    Instructions::Text(text.to_owned())
}

fn parts(parts: &Value) -> Instructions {
    Instructions::Parts(parts.as_array().unwrap().clone())
}

fn texts(span: &SpanRecord) -> Option<Vec<String>> {
    let instructions = span.json(names::SYSTEM_INSTRUCTIONS)?;
    let instructions = instructions.as_array().unwrap().iter();
    Some(
        instructions
            .map(|part| {
                assert_eq!(part["type"], "text");
                part["content"].as_str().unwrap().to_owned()
            })
            .collect(),
    )
}

fn roles(span: &SpanRecord) -> Vec<Value> {
    let messages = span.json(names::INPUT_MESSAGES).unwrap();
    let messages = messages.as_array().unwrap().iter();
    messages.map(|message| message["role"].clone()).collect()
}

#[tokio::test]
async fn test_chat_client_observability_with_instructions() {
    with_instructions(false).await;
}

#[tokio::test]
async fn test_chat_client_streaming_observability_with_instructions() {
    with_instructions(true).await;
}

async fn with_instructions(is_streamed: bool) {
    let probe = Probe::new(SENSITIVE);
    let options = with(text("You are a helpful assistant."));
    let span = probe.span(model(), options, is_streamed).await;
    assert_eq!(texts(&span).unwrap(), ["You are a helpful assistant."]);
    assert_eq!(roles(&span), ["user"]);
}

#[tokio::test]
async fn test_chat_client_baseline_semconv_omits_system_instructions() {
    let probe = Probe::new(BASELINE);
    let options = with(text("You are a helpful assistant."));
    let span = probe.span(model(), options, false).await;
    assert_eq!(span.get(names::SYSTEM_INSTRUCTIONS), None);
}

#[tokio::test]
async fn test_chat_client_observability_with_system_message_and_instructions() {
    let messages = vec![
        Message::system("Original system message"),
        Message::user("Test message"),
    ];
    let (_probe, span) = span_of(messages, Some("Framework system instruction")).await;
    let instructions = span.json(names::SYSTEM_INSTRUCTIONS).unwrap();
    let expected = json!([{"type": "text", "content": "Framework system instruction"}]);
    assert_eq!(instructions, expected);
    assert_eq!(roles(&span), ["system", "user"]);
    let input = span.json(names::INPUT_MESSAGES).unwrap();
    assert_eq!(input[0]["parts"][0]["content"], "Original system message");
    assert_eq!(input[1]["parts"][0]["content"], "Test message");
}

#[tokio::test]
async fn test_chat_client_observability_without_instructions() {
    assert_eq!(recorded(None).await, None);
}

#[tokio::test]
async fn test_chat_client_observability_with_empty_instructions() {
    assert_eq!(recorded(text("")).await, None);
}

#[tokio::test]
async fn test_chat_client_observability_with_list_instructions() {
    let texts = recorded(parts(&json!(["Instruction 1", "Instruction 2"]))).await;
    assert_eq!(texts.unwrap(), ["Instruction 1", "Instruction 2"]);
}

#[tokio::test]
async fn test_system_instructions_preserves_non_ascii_characters() {
    let chinese = "你好世界";
    let (_probe, span) = span_of(vec![Message::user("Test")], Some(chinese)).await;
    let raw = span.get(names::SYSTEM_INSTRUCTIONS).unwrap();
    assert!(raw.contains(chinese));
    assert!(!raw.contains("\\u"));
    assert_eq!(texts(&span).unwrap(), [chinese]);
    assert_eq!(roles(&span), ["user"]);
}

#[tokio::test]
async fn test_get_instructions_from_options_none() {
    let probe = Probe::new(SENSITIVE);
    let span = probe.span(model(), ChatOptions::default(), false).await;
    assert_eq!(texts(&span), None);
}

#[tokio::test]
async fn test_get_instructions_from_options_dict_with_instructions() {
    assert_eq!(recorded(text("do stuff")).await.unwrap(), ["do stuff"]);
    assert_eq!(recorded(None).await, None);
}

#[tokio::test]
async fn test_get_instructions_from_options_list_of_strings() {
    let texts = recorded(parts(&json!(["do stuff", "be brief"]))).await;
    assert_eq!(texts.unwrap(), ["do stuff", "be brief"]);
}

#[tokio::test]
async fn test_get_instructions_from_options_structured_blocks() {
    let cache = json!({"type": "ephemeral", "ttl": "1h"});
    let first = json!({"type": "text", "text": "Stable.", "cache_control": cache});
    let second = json!({"type": "text", "text": "Dynamic."});
    let texts = recorded(parts(&json!([first, second]))).await;
    assert_eq!(texts.unwrap(), ["Stable.", "Dynamic."]);
    let texts = recorded(parts(&json!([first]))).await;
    assert_eq!(texts.unwrap(), ["Stable."]);
}

#[tokio::test]
async fn test_get_instructions_from_options_mixed_structured_and_text() {
    let cache = json!({"type": "ephemeral"});
    let first = json!({"type": "text", "text": "Stable.", "cache_control": cache});
    let second = "Appended by a context provider";
    let texts = recorded(parts(&json!([first, second]))).await;
    assert_eq!(texts.unwrap(), ["Stable.", second]);
}

#[tokio::test]
async fn test_get_instructions_from_options_without_extractable_text() {
    let image = json!({"type": "image", "source": {"data": "..."}});
    for useless in [json!([image]), json!([]), json!([42])] {
        assert_eq!(recorded(parts(&useless)).await, None);
    }
}
