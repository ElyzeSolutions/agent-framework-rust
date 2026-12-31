//! `InputConverterTests.cs`: items of the protocol as messages.

use serde_json::{Value, json};

use crate::support::convert::{From, assert_read, read};
use crate::support::{Caller, host, input_of, says};

fn message(role: &str, part: Value) -> Value {
    json!({"type": "message", "id": "msg_1", "status": "completed", "role": role, "content": [part]})
}

/// The part becomes this content.
#[track_caller]
fn assert_part(from: From, role: &str, part: Value, content: Value) {
    assert_read(from, &message(role, part), role, &json!([content]));
}

#[tokio::test]
async fn convert_input_to_messages_empty_request_returns_empty_list() {
    let agent = says("hosted");
    let caller = Caller::local(host(&agent));
    caller.send(json!({"input": []})).await.complete();
    assert!(input_of(&agent, 0).is_empty());
}

#[test]
fn convert_output_items_to_messages_function_tool_call_output_without_payload_restores_empty_result()
 {
    let item = json!({
        "type": "function_call_output", "id": "fco_inventory", "call_id": "call_inventory",
    });
    let message = read(From::Store, &item);
    assert_eq!(message["role"], "tool");
    let contents = message["contents"].as_array().unwrap();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0]["type"], "function_result");
    assert_eq!(contents[0]["call_id"], "call_inventory");
    assert_eq!(contents[0]["result"], "");
}

#[test]
fn convert_input_to_messages_file_content_with_plain_data_uri_preserves_attachment() {
    let uri = "data:text/plain,plain-text";
    let part = json!({"type": "input_file", "file_data": uri, "filename": "notes.txt"});
    let content = json!({
        "type": "data", "uri": uri, "additional_properties": {"filename": "notes.txt"},
    });
    assert_part(From::Caller, "user", part, content);
}

fn assert_summary(from: From) {
    let part = json!({"type": "summary_text", "text": "a summary"});
    let content = json!({"type": "text", "text": "a summary"});
    assert_part(from, "assistant", part, content);
}

fn assert_reasoning(from: From) {
    let part = json!({"type": "reasoning_text", "text": "internal reasoning"});
    let content = json!({"type": "text_reasoning", "text": "internal reasoning"});
    assert_part(from, "assistant", part, content);
}

fn assert_screenshot(from: From, url: &str, kind: &str) {
    let part = json!({"type": "computer_screenshot", "image_url": url});
    assert_part(from, "user", part, json!({"type": kind, "uri": url}));
}

#[test]
fn convert_items_to_messages_summary_text_content_produces_text_content() {
    assert_summary(From::Caller);
}

#[test]
fn convert_items_to_messages_reasoning_text_content_produces_text_reasoning_content() {
    assert_reasoning(From::Caller);
}

#[test]
fn convert_items_to_messages_computer_screenshot_content_http_url_produces_uri_content() {
    assert_screenshot(From::Caller, "https://example.com/screen.png", "uri");
}

#[test]
fn convert_items_to_messages_computer_screenshot_content_data_uri_produces_data_content() {
    assert_screenshot(From::Caller, "data:image/png;base64,iVBORw0KGgo=", "data");
}

#[test]
fn convert_output_items_to_messages_summary_text_content_produces_text_content() {
    assert_summary(From::Store);
}

#[test]
fn convert_output_items_to_messages_reasoning_text_content_produces_text_reasoning_content() {
    assert_reasoning(From::Store);
}

#[test]
fn convert_output_items_to_messages_computer_screenshot_content_produces_uri_content() {
    assert_screenshot(From::Store, "https://example.com/screen.png", "uri");
}
