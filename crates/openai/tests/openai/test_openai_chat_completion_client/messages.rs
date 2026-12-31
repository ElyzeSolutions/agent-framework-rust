//! Texts, calls and approvals of one message.

use agent_framework_core::types::{Content, Message, Role};
use serde_json::{Value, json};

use crate::completions::{write, write_one};
use crate::requests::{NOTHING, assistant, user};

fn call(id: &str, name: &str, arguments: &str) -> Content {
    Content::function_call(id, name, arguments)
}

fn ids(message: &Value) -> Vec<&str> {
    let calls = message["tool_calls"].as_array().unwrap();
    calls.iter().map(|it| it["id"].as_str().unwrap()).collect()
}

#[test]
fn test_prepare_message_with_function_call_before_text_keeps_single_assistant_message() {
    let sent = write_one(assistant(vec![
        call("call_abc", "get_weather", r#"{"city": "NYC"}"#),
        Content::text("Checking the weather now."),
    ]));
    assert_eq!(sent["content"], "Checking the weather now.");
    assert_eq!(ids(&sent), ["call_abc"]);
}

#[test]
fn test_prepare_message_with_parallel_function_calls_after_text_keeps_single_assistant_message() {
    let sent = write_one(assistant(vec![
        Content::text("Looking both up."),
        call("call_1", "get_weather", r#"{"city": "NYC"}"#),
        call("call_2", "get_weather", r#"{"city": "LA"}"#),
    ]));
    assert_eq!(sent["content"], "Looking both up.");
    assert_eq!(ids(&sent), ["call_1", "call_2"]);
}

#[test]
fn test_prepare_message_with_image_between_text_and_function_call_stays_separate() {
    let image = Content::uri("https://example.com/image.png", Some("image/png"));
    let sent = write(assistant(vec![
        Content::text("First."),
        image.unwrap(),
        call("call_2", "get_weather", "{}"),
    ]));
    let [text, image, last] = <[_; 3]>::try_from(sent).unwrap();
    assert_eq!(text, json!({"role": "assistant", "content": "First."}));
    assert_eq!(image["content"][0]["type"], "image_url");
    assert!(last.get("content").is_none());
    assert_eq!(ids(&last), ["call_2"]);
}

#[test]
fn test_multiple_function_calls_in_single_message() {
    let sent = write_one(assistant(vec![
        call("call_1", "func_1", r#"{"a": 1}"#),
        call("call_2", "func_2", r#"{"b": 2}"#),
    ]));
    assert_eq!(ids(&sent), ["call_1", "call_2"]);
}

#[test]
fn test_function_approval_content_is_skipped_in_preparation() {
    let call = || call("call_123", "dangerous_action", r#"{"confirm": true}"#);
    let request = || Content::approval_request("approval_001", call());
    let response = Content::approval_response("approval_001", false, Some(call()));
    assert_eq!(write(assistant(vec![request()])), NOTHING);
    assert_eq!(write(user(vec![response])), NOTHING);
    let text = "I need approval for this action.";
    let mixed = write_one(assistant(vec![Content::text(text), request()]));
    assert_eq!(mixed["content"], text);
}

#[test]
fn test_prepare_system_message_content_is_string() {
    let text = "You are a helpful assistant.";
    assert_eq!(
        write_one(Message::system(text)),
        json!({"role": "system", "content": text})
    );
}

#[test]
fn test_prepare_developer_message_content_is_string() {
    let message = Message::new(Role::DEVELOPER, vec![Content::text("Follow these rules.")]);
    assert_eq!(
        write_one(message),
        json!({"role": "developer", "content": "Follow these rules."})
    );
}

#[test]
fn test_prepare_system_message_multiple_text_contents_joined() {
    let texts = ["You are a helpful assistant.", "Be concise."];
    let message = Message::new(Role::SYSTEM, texts.map(Content::text).to_vec());
    assert_eq!(
        write_one(message),
        json!({"role": "system", "content": texts.join("\n")})
    );
}

#[test]
fn test_prepare_assistant_message_text_content_is_string() {
    assert_eq!(
        write_one(Message::assistant("Sure, I can help.")),
        json!({"role": "assistant", "content": "Sure, I can help."})
    );
}
