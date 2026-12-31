//! The header with the model that really answered.

use crate::answers::{answer, context, delta, read, stream, stream_with, with_served_model};
use serde_json::json;

#[test]
fn test_served_model_header_overrides_response_model() {
    let answer = read(&answer(json!([])), &with_served_model("gpt-4o-2024-08-06")).unwrap();
    assert_eq!(answer.model.as_deref(), Some("gpt-4o-2024-08-06"));
}

#[test]
fn test_served_model_header_absent_keeps_response_model() {
    let answer = read(&answer(json!([])), &context()).unwrap();
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

#[test]
fn test_served_model_header_empty_string_does_not_override() {
    let answer = read(&answer(json!([])), &with_served_model("   ")).unwrap();
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

/// Structured output takes the same way as each other answer.
#[test]
fn test_served_model_header_captured_on_parse_path() {
    let text = json!({"type": "output_text", "text": r#"{"location":"Seattle"}"#});
    let output = json!([{"type": "message", "id": "msg_1", "content": [text]}]);
    let answer = read(&answer(output), &with_served_model("gpt-4o-2024-08-06")).unwrap();
    assert_eq!(answer.model.as_deref(), Some("gpt-4o-2024-08-06"));
}

#[test]
fn test_served_model_header_propagated_to_streaming_updates() {
    let events = [
        delta("output_text", "text_item", "Hello"),
        delta("output_text", "text_item", " world"),
    ];
    let read = stream_with(&events, with_served_model("gpt-4o-2024-08-06"));
    assert_eq!(read.updates.len(), 2);
    for update in &read.updates {
        assert_eq!(update.model.as_deref(), Some("gpt-4o-2024-08-06"));
    }
}

#[test]
fn test_served_model_header_aggregates_into_final_streaming_response() {
    let events = [delta("output_text", "text_item", "Hello")];
    let read = stream_with(&events, with_served_model("gpt-4o-2024-08-06"));
    let model = read.answer().model.as_deref();
    assert_eq!(model, Some("gpt-4o-2024-08-06"));
}

#[test]
fn test_served_model_header_absent_in_streaming_updates() {
    let read = stream(&[delta("output_text", "text_item", "Hello")]);
    assert_eq!(read.updates.len(), 1);
    for update in &read.updates {
        assert_eq!(update.model.as_deref(), Some("test-model"));
    }
}

/// Python cannot know the header here, because a function of its provider library hides it. Structured output has no path of its
/// own in Rust, so the real model is known. The test checks that: with the header its model, and without it the model of the client.
#[test]
fn test_served_model_header_not_captured_for_streaming_text_format() {
    let events = [delta(
        "output_text",
        "text_item",
        r#"{"location":"Seattle"}"#,
    )];
    let cases = [
        (context(), "test-model"),
        (with_served_model("gpt-4o-2024-08-06"), "gpt-4o-2024-08-06"),
    ];
    for (context, expected) in cases {
        let read = stream_with(&events, context);
        assert_eq!(read.updates.len(), 1);
        assert_eq!(read.updates[0].model.as_deref(), Some(expected));
    }
}
