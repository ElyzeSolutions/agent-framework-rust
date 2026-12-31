//! What the model refused to do.

use agent_framework_core::types::Content;
use serde_json::{Value, json};

use crate::completions::{delta, message, update, write_one};
use crate::requests::{assistant, user};

fn marker() -> Value {
    json!({"core": {"model_output_kind": "refusal"}, "model_output_kind": "refusal"})
}

/// The texts with their properties.
fn texts(contents: &[Content]) -> Vec<(&str, Value)> {
    contents
        .iter()
        .map(|it| {
            let properties = it.additional_properties.clone();
            (it.as_text().unwrap(), Value::Object(properties))
        })
        .collect()
}

#[test]
fn test_streaming_chunk_with_refusal() {
    let update = update(delta(
        json!({"refusal": "I cannot help.", "role": "assistant"}),
    ));
    assert_eq!(texts(&update.contents), [("I cannot help.", marker())]);
}

#[test]
fn test_parse_text_with_refusal() {
    let text = "I cannot provide that information.";
    let message = message(json!({"role": "assistant", "content": null, "refusal": text}));
    assert_eq!(texts(&message.contents), [(text, marker())]);
}

#[test]
fn test_parse_text_and_refusal_preserves_both() {
    let message = message(json!({
        "role": "assistant",
        "content": "Partial answer.",
        "refusal": "I cannot continue.",
    }));
    let expected = [
        ("Partial answer.", json!({})),
        ("I cannot continue.", marker()),
    ];
    assert_eq!(texts(&message.contents), expected);
}

fn refusal(text: &str) -> Content {
    Content::text(text).with_property("model_output_kind", "refusal")
}

#[test]
fn test_prepare_marked_refusal_uses_native_assistant_field_and_text_fallback() {
    let text = "I cannot help with that.";
    assert_eq!(
        write_one(assistant(vec![refusal(text)])),
        json!({"role": "assistant", "content": null, "refusal": text})
    );
    assert_eq!(
        write_one(user(vec![refusal(text)])),
        json!({"role": "user", "content": text})
    );
}

#[test]
fn test_prepare_mixed_text_and_refusal_uses_one_assistant_message() {
    let text = Content::text("Partial answer.");
    assert_eq!(
        write_one(assistant(vec![text, refusal("I cannot continue.")])),
        json!({
            "role": "assistant",
            "content": "Partial answer.",
            "refusal": "I cannot continue.",
        })
    );
}

#[test]
fn test_prepare_text_refusal_text_uses_one_assistant_message() {
    let message = assistant(vec![Content::text("A"), refusal("B"), Content::text("C")]);
    assert_eq!(
        write_one(message),
        json!({"role": "assistant", "content": "A\nC", "refusal": "B"})
    );
}
