use agent_framework_core::types::{
    Content, ContentKind, FunctionResult, MediaContent, Message, Role, ToolOutput,
};
use serde_json::{Value, json};

use crate::logs::logs_of;
use crate::service::{assistant, messages};

#[test]
fn test_message_conversion_roles() {
    let call = Content::function_call("call123AB", "lookup", r#"{"q": "x"}"#);
    let sent = messages(vec![
        Message::system("You are helpful."),
        Message::user("Question?"),
        assistant(vec![Content::text("Let me check."), call]),
        Message::tool(vec![Content::function_result("call123AB", "42")]),
    ]);
    let function = json!({"name": "lookup", "arguments": r#"{"q": "x"}"#});
    let call = json!({"id": "call123AB", "type": "function", "function": function, "index": 0});
    let expected = [
        json!({"role": "system", "content": "You are helpful."}),
        json!({"role": "user", "content": "Question?"}),
        json!({"role": "assistant", "content": "Let me check.", "tool_calls": [call]}),
        json!({"role": "tool", "content": "42", "tool_call_id": "call123AB"}),
    ];
    assert_eq!(sent, expected);
}

/// What a message of a person with this content becomes.
fn user(contents: Vec<Content>) -> Value {
    messages(vec![Message::new(Role::USER, contents)]).remove(0)["content"].clone()
}

fn uri(address: &str, media_type: &str) -> Content {
    Content::uri(address, Some(media_type)).unwrap()
}

#[test]
fn test_message_conversion_image_content() {
    let address = "https://example.com/image.png";
    let content = user(vec![
        Content::text("What is this?"),
        uri(address, "image/png"),
    ]);
    let expected = json!([
        {"type": "text", "text": "What is this?"},
        {"type": "image_url", "image_url": address},
    ]);
    assert_eq!(content, expected);
}

#[test]
fn test_message_conversion_edge_cases() {
    let (sent, logs) = logs_of(|| {
        messages(vec![
            Message::new(Role::from("developer"), vec![Content::text("ignored")]),
            Message::new(Role::USER, vec![Content::error("ignored")]),
        ])
    });
    assert_eq!(sent, [json!({"role": "user", "content": ""})]);
    let logs = logs.concat();
    assert!(logs.contains("Skipping unsupported message role"));
    assert!(logs.contains("Skipping unsupported user content type"));

    let nowhere = Content::new(ContentKind::Uri(MediaContent {
        media_type: Some("image/png".into()),
        ..MediaContent::default()
    }));
    assert_eq!(user(vec![nowhere]), "");
    let document = uri("https://example.com/file.pdf", "application/pdf");
    let expected =
        json!([{"type": "document_url", "document_url": "https://example.com/file.pdf"}]);
    assert_eq!(user(vec![document]), expected);
    let sound = uri("https://example.com/audio.mp3", "audio/mpeg");
    assert_eq!(user(vec![sound]), "");
}

#[test]
fn test_assistant_and_tool_message_edge_cases() {
    let query = json!({"query": "x"}).as_object().unwrap().clone();
    let sent = messages(vec![assistant(vec![Content::function_call(
        "call", "lookup", query,
    )])]);
    let arguments = &sent[0]["tool_calls"][0]["function"]["arguments"];
    assert_eq!(*arguments, json!({"query": "x"}));

    let image = uri("https://example.com/image.png", "image/png");
    let rich = ToolOutput::from(vec![Content::text("text result"), image]);
    let mut named = Content::function_result("call", Value::Null);
    named
        .additional_properties
        .insert("name".into(), "lookup".into());
    let results = vec![
        Content::text("ignored"),
        Content::function_result("call", rich),
        named,
    ];
    let (sent, logs) = logs_of(|| messages(vec![Message::tool(results)]));
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["content"], "text result");
    assert_eq!(sent[1]["content"], "");
    assert_eq!(sent[1]["name"], "lookup");
    assert!(logs.concat().contains("Rich content items will be omitted"));
}

/// The text of a result that has no parts, only a value.
fn result_text(result: Option<Value>) -> Value {
    let result = Content::new(ContentKind::FunctionResult(FunctionResult {
        call_id: "call".into(),
        result,
        ..FunctionResult::default()
    }));
    messages(vec![Message::tool(vec![result])]).remove(0)["content"].clone()
}

/// A value that has no JSON form cannot be in a result of Rust.
#[test]
fn test_result_to_text_variants() {
    assert_eq!(result_text(None), "");
    assert_eq!(result_text(Some(json!("result"))), "result");
    assert_eq!(result_text(Some(json!({"value": 42}))), r#"{"value": 42}"#);
}

/// The id of a call and of its result, as Mistral gets them.
fn ids(id: &str) -> [String; 2] {
    let sent = messages(vec![
        assistant(vec![Content::function_call(id, "f", "{}")]),
        Message::tool(vec![Content::function_result(id, "x")]),
    ]);
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    [
        text(&sent[0]["tool_calls"][0]["id"]),
        text(&sent[1]["tool_call_id"]),
    ]
}

#[test]
fn test_sanitize_tool_call_id() {
    assert_eq!(ids("abc123XYZ"), ["abc123XYZ", "abc123XYZ"]);
    let [call, result] = ids("call_abc-123-too-long");
    assert_eq!(call.len(), 9);
    assert!(call.chars().all(char::is_alphanumeric));
    assert_eq!(call, result);
}
