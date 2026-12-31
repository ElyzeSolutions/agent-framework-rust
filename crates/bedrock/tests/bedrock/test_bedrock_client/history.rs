use agent_framework_core::types::{Content, Message, Role};
use agent_framework_testkit::Logs;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::service::{
    Service, assistant, client_of, conversation, of, says_hi, tool_result, whole,
};

fn call(id: &str, name: &str) -> Content {
    Content::function_call(id, name, "{}")
}

/// The ids of the results in a message.
fn results(message: &Value) -> Vec<&str> {
    let blocks = message["content"].as_array().unwrap().iter();
    blocks
        .map(|block| block["toolResult"]["toolUseId"].as_str().unwrap())
        .collect()
}

fn roles(messages: &[Value]) -> Vec<&str> {
    let roles = messages.iter().map(|message| message["role"].as_str());
    roles.map(Option::unwrap).collect()
}

#[test]
fn test_prepare_bedrock_messages_skips_unsupported_content_and_unmatched_tool_results() {
    let file = Content::data(b"x", "application/octet-stream");
    let answer = Content::function_result("call-1", json!({"answer": 42}));
    let messages = conversation(vec![
        Message::new(Role::USER, vec![file]),
        Message::new(Role::TOOL, vec![answer]),
        Message::user("hello"),
    ]);
    let expected = json!({"role": "user", "content": [{"text": "hello"}]});
    assert_eq!(messages, [expected]);
}

#[tokio::test]
async fn test_get_response_sends_user_images_as_image_blocks() {
    for (media_type, format) in [
        ("image/png", "png"),
        ("image/jpeg", "jpeg"),
        ("image/jpg", "jpeg"),
        ("IMAGE/PNG", "png"),
    ] {
        let service = Service::json(says_hi());
        let contents = vec![
            Content::text("What color is this image?"),
            Content::data(b"fake-image-bytes", media_type),
        ];
        let client = client_of(&service, "us.openai.gpt-6-sol");
        let request = of(vec![Message::new(Role::USER, contents)]);
        whole(&client, request).await.unwrap();
        let source = json!({"bytes": STANDARD.encode(b"fake-image-bytes")});
        let expected = json!([
            {"text": "What color is this image?"},
            {"image": {"format": format, "source": source}},
        ]);
        assert_eq!(service.calls()[0]["messages"][0]["content"], expected);
    }
}

#[test]
fn test_prepare_bedrock_messages_skips_images_outside_user_messages() {
    let image = Content::data(b"x", "image/png");
    let messages = conversation(vec![
        Message::user("Draw a square."),
        assistant(vec![Content::text("Here it is."), image]),
    ]);
    let expected = json!({"role": "assistant", "content": [{"text": "Here it is."}]});
    assert_eq!(messages[1], expected);
}

#[test]
fn test_prepare_bedrock_messages_skips_unsupported_image_formats() {
    for media_type in ["image/bmp", "image/svg+xml"] {
        let logs = Logs::start();
        let image = Content::data(b"x", media_type);
        let contents = vec![Content::text("Describe this."), image];
        let messages = conversation(vec![Message::new(Role::USER, contents)]);
        let expected = json!({"role": "user", "content": [{"text": "Describe this."}]});
        assert_eq!(messages, [expected]);
        assert!(logs.warnings().join("\n").contains(media_type));
    }
}

/// A result without an id belongs to the oldest open call, and one too many is left out. So is one for an unknown call.
#[test]
fn test_align_tool_results_handles_pending_edge_cases() {
    let nameless = || Content::function_result("", "");
    let contents = vec![Content::text("note"), nameless(), nameless()];
    let messages = conversation(vec![
        assistant(vec![call("call-1", "tool_a")]),
        Message::new(Role::TOOL, contents),
    ]);
    let content = messages[1]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[0], json!({"text": "note"}));
    assert_eq!(content[1]["toolResult"]["toolUseId"], "call-1");

    let messages = conversation(vec![
        assistant(vec![call("call-1", "tool_a")]),
        tool_result("other", ""),
    ]);
    assert_eq!(roles(&messages), ["assistant"]);
}

#[test]
fn test_prepare_bedrock_messages_preserves_separate_parallel_tool_results() {
    let messages = conversation(vec![
        assistant(vec![
            Content::function_call("c1", "tool_a", r#"{"arg": "value1"}"#),
            Content::function_call("c2", "tool_b", r#"{"arg": "value2"}"#),
        ]),
        tool_result("c1", "result1"),
        tool_result("c2", "result2"),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user"]);
    let calls = messages[0]["content"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["toolUse"]["toolUseId"], "c1");
    assert_eq!(calls[1]["toolUse"]["toolUseId"], "c2");
    assert_eq!(results(&messages[1]), ["c1", "c2"]);
}

#[test]
fn test_prepare_bedrock_messages_rejects_duplicate_and_unknown_tool_results() {
    let messages = conversation(vec![
        assistant(vec![call("c1", "tool_a")]),
        tool_result("c1", "result1"),
        tool_result("c1", "result1"),
        tool_result("unknown-id", "result2"),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user"]);
    assert_eq!(results(&messages[1]), ["c1"]);
}

#[test]
fn test_prepare_bedrock_messages_handles_single_tool_call() {
    let messages = conversation(vec![
        assistant(vec![call("c1", "tool_a")]),
        tool_result("c1", "result1"),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user"]);
    assert_eq!(results(&messages[1]), ["c1"]);
}

#[test]
fn test_prepare_bedrock_messages_handles_parallel_results_in_one_message() {
    let both = vec![
        Content::function_result("c1", "result1"),
        Content::function_result("c2", "result2"),
    ];
    let messages = conversation(vec![
        assistant(vec![call("c1", "tool_a"), call("c2", "tool_b")]),
        Message::new(Role::TOOL, both),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user"]);
    assert_eq!(results(&messages[1]), ["c1", "c2"]);
}

#[test]
fn test_prepare_bedrock_messages_handles_three_parallel_separate_results() {
    let messages = conversation(vec![
        assistant(vec![
            call("c1", "tool_a"),
            call("c2", "tool_b"),
            call("c3", "tool_c"),
        ]),
        tool_result("c1", "result1"),
        tool_result("c2", "result2"),
        tool_result("c3", "result3"),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user"]);
    assert_eq!(results(&messages[1]), ["c1", "c2", "c3"]);
}

#[test]
fn test_prepare_bedrock_messages_does_not_merge_unrelated_messages() {
    let messages = conversation(vec![
        assistant(vec![call("c1", "tool_a"), call("c2", "tool_b")]),
        tool_result("c1", "result1"),
        tool_result("c2", "result2"),
        assistant(vec![Content::text("next response")]),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user", "assistant"]);
    assert_eq!(results(&messages[1]), ["c1", "c2"]);
}

#[test]
fn test_prepare_bedrock_messages_does_not_invent_missing_results() {
    let messages = conversation(vec![
        assistant(vec![call("c1", "tool_a"), call("c2", "tool_b")]),
        tool_result("c1", "result1"),
    ]);
    assert_eq!(roles(&messages), ["assistant", "user"]);
    assert_eq!(results(&messages[1]), ["c1"]);
}
