//! Texts, calls of tools and their results.

use agent_framework_core::types::{Content, ErrorKind, FunctionResult, Message, Role, ToolOutput};
use serde_json::{Value, json};

use crate::requests::{assistant, blocks, one, saved, tool_message, write};

/// A call of a server tool that the parser made.
pub(super) fn server_call(id: &str, input: Value) -> Content {
    let block = json!({"type": "server_tool_use", "id": id, "name": "web_search", "input": input});
    crate::answers::content(block)
}

fn result(parts: Vec<Content>) -> Value {
    let content = Content::from(FunctionResult::new("call_1", parts));
    let [block] = <[_; 1]>::try_from(blocks(tool_message(vec![content]))).unwrap();
    assert_eq!(block["type"], "tool_result");
    assert_eq!(block["tool_use_id"], "call_1");
    block["content"].clone()
}

#[test]
fn test_prepare_message_for_anthropic_text() {
    let content = json!([{"type": "text", "text": "Hello, world!"}]);
    let written = one(Message::user("Hello, world!"));
    assert_eq!(written, json!({"role": "user", "content": content}));
}

#[test]
fn test_prepare_message_for_anthropic_function_call() {
    let call = Content::function_call("call_123", "get_weather", r#"{"location":"San Francisco"}"#);
    let written = one(assistant(vec![call]));
    let expected = json!({"role": "assistant", "content": [{
        "type": "tool_use", "id": "call_123", "name": "get_weather", "input": {"location": "San Francisco"},
    }]});
    assert_eq!(written, expected);
}

#[test]
fn test_prepare_message_for_anthropic_server_tool_call() {
    let block = json!({
        "type": "server_tool_use", "id": "srvtoolu_123", "name": "web_search",
        "input": {"query": "Agent Framework"}, "caller": {"type": "direct"},
    });
    let content =
        json!({"server_tool_block": {"type": "server_tool_use", "caller": {"type": "direct"}}});
    let call = Content::function_call(
        "srvtoolu_123",
        "web_search",
        r#"{"query":"Agent Framework"}"#,
    )
    .with_property("anthropic", content);
    let written = one(assistant(vec![call]));
    assert_eq!(written, json!({"role": "assistant", "content": [block]}));
}

#[test]
fn test_prepare_message_for_anthropic_legacy_server_tool_call_uses_id_prefix() {
    let input = r#"{"query":"Agent Framework"}"#;
    let call = Content::function_call("srvtoolu_legacy", "web_search", input);
    let expected = json!([{
        "type": "server_tool_use", "id": "srvtoolu_legacy", "name": "web_search",
        "input": {"query": "Agent Framework"},
    }]);
    assert_eq!(one(assistant(vec![call]))["content"], expected);
}

#[test]
fn test_prepare_message_for_anthropic_does_not_infer_server_tool_from_hosted() {
    let mut call =
        Content::function_call("hosted-call", "external_hosted_tool", r#"{"value":"test"}"#);
    let body = call.as_function_call_mut().unwrap();
    (body.informational_only, body.hosted) = (true, true);
    let expected = json!([{
        "type": "tool_use", "id": "hosted-call", "name": "external_hosted_tool", "input": {"value": "test"},
    }]);
    assert_eq!(one(assistant(vec![call]))["content"], expected);
}

#[test]
fn test_prepare_message_for_anthropic_function_result() {
    let result = Content::function_result("call_123", "Sunny, 72°F");
    let written = one(tool_message(vec![result]));
    let expected = json!({"role": "user", "content": [{
        "type": "tool_result", "tool_use_id": "call_123", "is_error": false,
        "content": [{"type": "text", "text": "Sunny, 72°F"}],
    }]});
    assert_eq!(written, expected);
}

#[test]
fn test_prepare_message_for_anthropic_rejects_unrecoverable_legacy_server_tool_result() {
    let result = Content::function_result("srvtoolu_legacy", "lost structured result");
    let error = write(&[assistant(vec![result])]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
    assert!(error.to_string().contains("provider metadata is missing"));
}

#[test]
fn test_prepare_message_for_anthropic_preserves_redacted_error_status() {
    let diagnostic = "test-token-value at /srv/private/tool.py";
    let text = "Error: Function failed.";
    let mut failed = FunctionResult::new("call_123", vec![Content::text(text)]);
    failed.exception = Some(diagnostic.into());
    let message = saved(&tool_message(vec![failed.into()]));
    let written = one(message);
    let block = &written["content"][0];
    assert_eq!(block["is_error"], true);
    assert!(!written.to_string().contains(diagnostic));
    assert_eq!(block["content"][0]["text"], text);
}

#[test]
fn test_prepare_message_for_anthropic_function_result_with_data_image() {
    let image = Content::data(b"fake_image_bytes", "image/png");
    let written = result(vec![Content::text("Here is the image"), image]);
    let source =
        json!({"type": "base64", "media_type": "image/png", "data": "ZmFrZV9pbWFnZV9ieXRlcw=="});
    let text = json!({"type": "text", "text": "Here is the image"});
    assert_eq!(written, json!([text, {"type": "image", "source": source}]));
}

#[test]
fn test_prepare_message_for_anthropic_function_result_with_uri_image() {
    let url = "https://example.com/image.png";
    let written = result(vec![Content::uri(url, Some("image/png")).unwrap()]);
    let source = json!({"type": "url", "url": url});
    assert_eq!(written, json!([{"type": "image", "source": source}]));
}

#[test]
fn test_prepare_message_for_anthropic_function_result_with_unsupported_media() {
    let audio = Content::data(b"audio_bytes", "audio/wav");
    let written = result(vec![Content::text("Some text"), audio]);
    assert_eq!(written, json!([{"type": "text", "text": "Some text"}]));
}

#[test]
fn test_prepare_message_for_anthropic_function_result_all_unsupported_media() {
    let audio = Content::data(b"audio_bytes", "audio/wav");
    assert_eq!(result(vec![audio]), "");
}

#[test]
fn test_prepare_messages_preserves_parallel_server_tool_use() {
    let messages = [
        Message::user("Run both tools"),
        assistant(vec![
            server_call("srvtoolu_search", json!({"query": "Agent Framework"})),
            Content::function_call("toolu_local", "local_value", "{}"),
        ]),
        tool_message(vec![Content::function_result("toolu_local", "local-ok")]),
    ];
    for messages in [messages.clone(), messages.each_ref().map(saved)] {
        let written = write(&messages).unwrap();
        let roles: Vec<_> = written
            .iter()
            .map(|it| it["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "assistant", "user"]);
        assert_eq!(written[1]["content"][0]["type"], "server_tool_use");
        assert_eq!(written[1]["content"][0]["id"], "srvtoolu_search");
        assert_eq!(written[1]["content"][1]["type"], "tool_use");
        assert_eq!(written[2]["content"][0]["type"], "tool_result");
        assert_eq!(written[2]["content"][0]["tool_use_id"], "toolu_local");
    }
}

#[test]
fn test_prepare_messages_preserves_reused_server_tool_call_ids() {
    let found = json!([{
        "type": "web_search_result", "url": "https://example.com/first", "title": "First",
        "encrypted_content": "first-state",
    }]);
    let block = json!({"server_tool_block": {"type": "web_search_tool_result", "content": found}});
    let result = Content::function_result("srvtoolu_search", ToolOutput::from("first results"))
        .with_property("anthropic", block);
    let messages = [
        Message::user("Search once."),
        assistant(vec![server_call(
            "srvtoolu_search",
            json!({"query": "first"}),
        )]),
        assistant(vec![result, Content::text("First search done.")]),
        Message::user("Search again."),
        assistant(vec![server_call(
            "srvtoolu_search",
            json!({"query": "second"}),
        )]),
    ];
    for messages in [messages.clone(), messages.each_ref().map(saved)] {
        let written = write(&messages).unwrap();
        let blocks = written
            .iter()
            .flat_map(|it| it["content"].as_array().unwrap());
        let blocks: Vec<_> = blocks.filter(|block| block["type"] != "text").collect();
        let [first, result, second] = blocks[..] else {
            panic!("{blocks:?}")
        };
        assert_eq!(first["type"], "server_tool_use");
        assert_eq!(first["input"], json!({"query": "first"}));
        assert_eq!(result["type"], "web_search_tool_result");
        assert_eq!(result["tool_use_id"], "srvtoolu_search");
        assert_eq!(result["content"][0]["encrypted_content"], "first-state");
        assert_eq!(second["id"], "srvtoolu_search");
        assert_eq!(second["input"], json!({"query": "second"}));
    }
}

#[test]
fn test_prepare_message_with_image_data() {
    let written = one(Message::new(
        Role::USER,
        vec![Content::data(b"png", "image/png")],
    ));
    let source = json!({"type": "base64", "media_type": "image/png", "data": "cG5n"});
    let expected = json!({"role": "user", "content": [{"type": "image", "source": source}]});
    assert_eq!(written, expected);
}

#[test]
fn test_prepare_message_with_image_uri() {
    let url = "https://example.com/image.jpg";
    let image = Content::uri(url, Some("image/jpeg")).unwrap();
    let written = one(Message::new(Role::USER, vec![image]));
    let source = json!({"type": "url", "url": url});
    let expected = json!({"role": "user", "content": [{"type": "image", "source": source}]});
    assert_eq!(written, expected);
}

/// Without a content that the service takes, there is no message. Python sends one without content, which the service refuses.
#[test]
fn test_prepare_message_with_unsupported_data_type() {
    let pdf = Content::data(b"PDF data", "application/pdf");
    let written = write(&[Message::new(Role::USER, vec![pdf])]).unwrap();
    assert_eq!(written, Vec::<Value>::new());
}

#[test]
fn test_prepare_message_with_unsupported_uri_type() {
    let video = Content::uri("https://example.com/video.mp4", Some("video/mp4")).unwrap();
    let written = write(&[Message::new(Role::USER, vec![video])]).unwrap();
    assert_eq!(written, Vec::<Value>::new());
}
