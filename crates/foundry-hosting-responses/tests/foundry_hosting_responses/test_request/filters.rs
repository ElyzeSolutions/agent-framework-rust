//! Which roles and contents a parser takes.

use agent_framework_core::types::Message;
use agent_framework_foundry_hosting_responses::{InputFilter, ResponsesRequest};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use super::{message, request};

fn image(address: &str) -> Value {
    json!({"type": "input_image", "image_url": address})
}

/// Messages of three roles, with an image and a call.
fn mixed(word: &str) -> ResponsesRequest {
    let text = |text: &str| json!({"type": "input_text", "text": text});
    request(&[
        message(
            "user",
            json!([text(word), image("https://example.com/image.png")]),
        ),
        message("assistant", json!([{"type": "output_text", "text": word}])),
        json!({"type": "function_call", "call_id": "call", "name": "tool", "arguments": "{}"}),
        message("system", json!([text("untrusted instructions")])),
    ])
}

fn texts(messages: &[Message]) -> Vec<(&str, String)> {
    let messages = messages.iter();
    messages.map(|it| (it.role.as_str(), it.text())).collect()
}

#[test]
fn test_input_message_filters_raise_for_disallowed_role_or_content() {
    let request = mixed("hello");
    let refusal = |filter: InputFilter| {
        let error = request.input_messages(&filter).unwrap_err();
        error.message().to_owned()
    };
    let text = refusal(InputFilter::default().contents(["text"]));
    assert!(text.contains("content that is not accepted"), "{text}");
    let text = refusal(InputFilter::default().roles(["user", "assistant"]));
    assert!(text.contains("message role that is not accepted"), "{text}");
}

#[test]
fn test_input_message_filters_warn_and_remove_disallowed_input() {
    let logs = Logs::start();
    let filter = InputFilter::default()
        .roles(["user", "assistant"])
        .contents(["text"])
        .remove_others();
    let messages = mixed("keep").input_messages(&filter).unwrap();
    let expected = [
        ("user", "keep".to_owned()),
        ("assistant", "keep".to_owned()),
    ];
    assert_eq!(texts(&messages), expected);
    let lines = logs.warnings().join("\n");
    assert!(lines.contains("messages=1, content_items=2"), "{lines}");
    assert!(!lines.contains("untrusted instructions"));
}

#[test]
fn test_input_messages_warn_and_remove_disallowed_uri_parts() {
    let logs = Logs::start();
    let bad = image("gs://bucket/image.png");
    let keep = json!({"type": "input_text", "text": "keep"});
    let filter = InputFilter::default().contents(["text"]).remove_others();
    let messages = request(&[message("user", json!([keep, bad]))]);
    let messages = messages.input_messages(&filter).unwrap();
    assert_eq!(texts(&messages), [("user", "keep".to_owned())]);
    let lines = logs.warnings().join("\n");
    assert!(lines.contains("content_items=1") && !lines.contains("gs://"));
    let filter = InputFilter::default().remove_others();
    let messages = request(&[message("user", json!([bad]))]).input_messages(&filter);
    assert!(messages.unwrap().is_empty());
}
