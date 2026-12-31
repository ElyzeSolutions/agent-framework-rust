use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, ContentKind, MediaContent, Message, Role};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::logs::logs_of;
use crate::service::{assistant, body_of, parts};

/// An image with one point.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn system(body: &Value) -> &str {
    body["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .unwrap()
}

fn instructions(text: &str) -> ChatOptions {
    ChatOptions {
        instructions: Some(text.into()),
        ..ChatOptions::default()
    }
}

fn contents(messages: Vec<Message>) -> Vec<Value> {
    let body = body_of(messages, ChatOptions::default());
    body["contents"].as_array().unwrap().clone()
}

fn roles(contents: &[Value]) -> Vec<&str> {
    contents
        .iter()
        .map(|content| content["role"].as_str().unwrap())
        .collect()
}

fn call(id: &str, name: &str) -> Content {
    Content::function_call(id, name, "")
}

fn result(id: &str, text: &str) -> Message {
    Message::tool(vec![Content::function_result(id, text)])
}

#[test]
fn test_system_message_extracted_to_system_instruction() {
    let messages = vec![Message::system("You are concise."), Message::user("Hi")];
    let body = body_of(messages, ChatOptions::default());
    assert_eq!(system(&body), "You are concise.");
    assert_eq!(body["contents"].as_array().unwrap().len(), 1);
}

#[test]
fn test_multiple_system_messages_concatenated() {
    let messages = vec![
        Message::system("Be concise."),
        Message::system("Use bullet points."),
        Message::user("Hi"),
    ];
    let body = body_of(messages, ChatOptions::default());
    assert_eq!(system(&body), "Be concise.\nUse bullet points.");
}

#[test]
fn test_instructions_option_merged_with_system_instruction() {
    let messages = vec![Message::system("Be concise."), Message::user("Hi")];
    let body = body_of(messages, instructions("Always respond in French."));
    assert_eq!(system(&body), "Always respond in French.\nBe concise.");
}

#[test]
fn test_instructions_option_without_system_message() {
    let body = body_of(vec![Message::user("Hi")], instructions("Be helpful."));
    assert_eq!(system(&body), "Be helpful.");
}

#[test]
fn test_assistant_role_mapped_to_model() {
    let contents = contents(vec![
        Message::user("Hello"),
        Message::assistant("Hi there"),
        Message::user("Follow up"),
    ]);
    assert_eq!(roles(&contents), ["user", "model", "user"]);
}

#[test]
fn test_tool_messages_collapsed_into_single_user_message() {
    let contents = contents(vec![
        Message::user("Run both"),
        assistant(vec![call("c1", "tool_a"), call("c2", "tool_b")]),
        result("c1", "res_a"),
        result("c2", "res_b"),
    ]);
    assert_eq!(roles(&contents), ["user", "model", "user"]);
    assert_eq!(contents[2]["parts"].as_array().unwrap().len(), 2);
}

#[test]
fn test_function_result_name_resolved_from_call_history() {
    let contents = contents(vec![
        Message::user("Go"),
        assistant(vec![call("call-42", "get_weather")]),
        result("call-42", "sunny"),
    ]);
    assert_eq!(contents[2]["role"], "user");
    let expected = json!({"id": "call-42", "name": "get_weather", "response": {"result": "sunny"}});
    assert_eq!(contents[2]["parts"][0]["functionResponse"], expected);
}

/// A call without an id gets one, and its result gets the same one.
#[test]
fn test_function_result_resolved_when_call_id_was_generated() {
    let contents = contents(vec![
        Message::user("Go"),
        assistant(vec![call("", "get_weather"), call("", "get_time")]),
        result("", "sunny"),
        result("", "noon"),
    ]);
    for (index, name) in ["get_weather", "get_time"].into_iter().enumerate() {
        let call = &contents[1]["parts"][index]["functionCall"];
        let result = &contents[2]["parts"][index]["functionResponse"];
        assert!(call["id"].as_str().unwrap().starts_with("tool-call-"));
        assert_eq!(call["id"], result["id"]);
        assert_eq!(
            (&call["name"], &result["name"]),
            (&json!(name), &json!(name))
        );
    }
}

#[test]
fn test_function_result_without_matching_call_is_skipped() {
    let (contents, logs) = logs_of(|| {
        contents(vec![
            Message::user("Go"),
            result("unknown-id", "oops"),
            Message::user("What happened?"),
        ])
    });
    assert_eq!(contents.len(), 2);
    assert!(
        logs.iter()
            .any(|line| line.contains("WARN") && line.contains("unknown-id"))
    );
}

#[test]
fn test_message_with_only_unsupported_content_type_is_skipped() {
    let contents = contents(vec![
        Message::new(Role::USER, vec![Content::function_result("x", "y")]),
        Message::user("Follow up"),
    ]);
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0]["parts"][0]["text"], "Follow up");
}

#[test]
fn test_non_function_result_content_in_tool_message_is_skipped() {
    let contents = contents(vec![
        Message::user("Hi"),
        Message::tool(vec![Content::text("unexpected")]),
    ]);
    assert_eq!(contents.len(), 1);
}

fn png() -> Vec<u8> {
    STANDARD.decode(PNG).unwrap()
}

/// A content that no function of the framework makes, but that saved data can have.
fn data(uri: &str) -> Content {
    let uri = uri.to_owned();
    Content::new(ContentKind::Data(MediaContent {
        uri,
        ..MediaContent::default()
    }))
}

#[test]
fn test_data_content_converted_to_inline_data_part() {
    let parts = parts(vec![Content::data(png(), "image/png")]);
    assert_eq!(
        parts,
        [json!({"inlineData": {"mimeType": "image/png", "data": PNG}})]
    );
}

#[test]
fn test_data_uri_content_converted_to_inline_data_part() {
    let content = Content::uri(format!("data:image/png;base64,{PNG}"), None).unwrap();
    let parts = parts(vec![content]);
    assert_eq!(
        parts,
        [json!({"inlineData": {"mimeType": "image/png", "data": PNG}})]
    );
}

#[test]
fn test_external_uri_content_converted_to_file_data_part() {
    let uri = "https://example.com/image.png";
    let parts = parts(vec![Content::uri(uri, Some("image/png")).unwrap()]);
    assert_eq!(
        parts,
        [json!({"fileData": {"fileUri": uri, "mimeType": "image/png"}})]
    );
}

#[test]
fn test_text_and_image_content_both_reach_the_model() {
    let text = Content::text("What is in this image?");
    let parts = parts(vec![text, Content::data(png(), "image/png")]);
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["text"], "What is in this image?");
    assert!(parts[1]["inlineData"].is_object());
}

#[test]
fn test_non_base64_data_uri_is_skipped() {
    let (parts, logs) = logs_of(|| parts(vec![data("data:text/plain,hello")]));
    assert_eq!(parts.len(), 0);
    assert!(
        logs.iter()
            .any(|line| line.contains("WARN") && line.contains("base64"))
    );
}

#[test]
fn test_data_uri_media_type_parameters_are_stripped() {
    let uri = "data:text/plain;charset=utf-8;base64,aGVsbG8=";
    let parts = parts(vec![Content::uri(uri, None).unwrap()]);
    assert_eq!(parts[0]["inlineData"]["mimeType"], "text/plain");
}

#[test]
fn test_data_uri_media_type_detected_from_bytes_when_missing() {
    let parts = parts(vec![data(&format!("data:;base64,{PNG}"))]);
    assert_eq!(parts[0]["inlineData"]["mimeType"], "image/png");
}

#[test]
fn test_external_uri_without_inferable_media_type_is_passed_through() {
    let uri = "https://api.example.com/files/123";
    let content = Content::uri(uri, None).unwrap();
    let (parts, logs) = logs_of(|| parts(vec![content]));
    assert_eq!(parts, [json!({"fileData": {"fileUri": uri}})]);
    assert!(logs.iter().any(|line| line.contains("media_type")));
}

/// The result of a tool as Gemini gets it.
fn coerced(value: Value) -> Value {
    let mut content = Content::function_result("c", "");
    content.as_function_result_mut().unwrap().result = Some(value);
    let messages = vec![
        assistant(vec![call("c", "f")]),
        Message::tool(vec![content]),
    ];
    contents(messages)[1]["parts"][0]["functionResponse"]["response"].clone()
}

#[test]
fn test_coerce_to_dict_with_dict_input() {
    assert_eq!(coerced(json!({"key": "value"})), json!({"key": "value"}));
}

#[test]
fn test_coerce_to_dict_with_json_string() {
    assert_eq!(
        coerced(json!(r#"{"key": "value"}"#)),
        json!({"key": "value"})
    );
}

#[test]
fn test_coerce_to_dict_with_plain_string() {
    assert_eq!(coerced(json!("some text")), json!({"result": "some text"}));
}

#[test]
fn test_coerce_to_dict_with_none() {
    assert_eq!(coerced(Value::Null), json!({"result": ""}));
}

#[test]
fn test_coerce_to_dict_with_numeric_value() {
    assert_eq!(coerced(json!(42)), json!({"result": "42"}));
}

#[test]
fn test_coerce_to_dict_with_json_array_string() {
    assert_eq!(coerced(json!("[1, 2, 3]")), json!({"result": "[1, 2, 3]"}));
}

#[test]
fn test_coerce_to_dict_with_json_string_literal() {
    assert_eq!(
        coerced(json!(r#""hello""#)),
        json!({"result": r#""hello""#})
    );
}
