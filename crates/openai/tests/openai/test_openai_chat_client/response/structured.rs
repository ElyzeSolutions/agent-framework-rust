//! An answer in the form that the caller asked for.

use agent_framework_core::types::ContentKind;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::answers::{answer, context, delta, read, stream, whole_part, with};

#[derive(Debug, PartialEq, Deserialize)]
pub struct OutputStruct {
    pub location: String,
    pub weather: Option<String>,
}

#[test]
fn test_response_format_parse_path() {
    let body = json!({
        "id": "parsed_response_123",
        "model": "test-model",
        "created_at": 1_000_000_000,
        "metadata": {},
        "conversation": null,
    });
    let answer = read(&body, &context()).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("parsed_response_123"));
    assert_eq!(
        answer.conversation_id.as_deref(),
        Some("parsed_response_123")
    );
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

#[test]
fn test_response_format_parse_path_with_conversation_id() {
    let body = with(json!({
        "id": "parsed_response_123",
        "conversation": {"id": "conversation_456"},
    }));
    let answer = read(&body, &context()).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("parsed_response_123"));
    assert_eq!(answer.conversation_id.as_deref(), Some("conversation_456"));
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

#[test]
fn test_response_format_dict_parse_path() {
    let text = json!({
        "type": "output_text",
        "text": r#"{"answer": "Parsed"}"#,
        "annotations": [],
        "logprobs": null,
    });
    let mut body = answer(json!([{"type": "message", "content": [text]}]));
    body["id"] = json!("response_123");
    let answer = read(&body, &context()).unwrap();
    assert_eq!(answer.response_id.as_deref(), Some("response_123"));
    let value: Value = answer.parse().unwrap().unwrap();
    assert_eq!(value, json!({"answer": "Parsed"}));
}

#[test]
fn test_streaming_text_format_preserves_final_structured_output() {
    let text = r#"{"location":"Seattle","weather":"Sunny"}"#;
    let read = stream(&[delta("output_text", "text_item", text)]);
    let answer = read.answer();
    assert_eq!(answer.model.as_deref(), Some("test-model"));
    let expected = OutputStruct {
        location: "Seattle".into(),
        weather: Some("Sunny".into()),
    };
    assert_eq!(answer.parse().unwrap(), Some(expected));
}

#[test]
fn test_inner_get_response_streaming_with_response_format_uses_done_snapshot() {
    let read = stream(&[
        delta("reasoning_text", "reasoning_stream", "Hello "),
        whole_part("reasoning_text", "reasoning_stream", "text", "Hello "),
    ]);
    let contents = read.updates.iter().flat_map(|update| &update.contents);
    let pieces: Vec<_> = contents
        .map(|content| match &content.kind {
            ContentKind::Reasoning(reasoning) => reasoning.text.as_deref().unwrap(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(pieces, ["Hello ", "Hello "]);
    let contents = read.contents();
    let reasoning = contents[0].as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("Hello "));
}
