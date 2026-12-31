//! Calls of tools of an MCP server.

use agent_framework_core::types::{Content, ErrorKind, McpCall, McpResult, ToolOutput};
use serde_json::{Value, json};

use crate::answers::{content, full_block, stream_blocks};
use crate::requests::{assistant, blocks, one, saved, tool_message, write};

fn result(output: Option<ToolOutput>) -> Value {
    let call_id = "mcp_call_123".to_owned();
    let written = one(tool_message(vec![McpResult { call_id, output }.into()]));
    assert_eq!(written["role"], "user");
    let [block] = <[_; 1]>::try_from(crate::requests::list(&written["content"])).unwrap();
    assert_eq!(block["type"], "mcp_tool_result");
    assert_eq!(block["tool_use_id"], "mcp_call_123");
    block["content"].clone()
}

fn result_block(is_error: Value, text: &str) -> Value {
    json!({
        "type": "mcp_tool_result", "tool_use_id": "call_123", "is_error": is_error,
        "content": [{"type": "text", "text": text}],
    })
}

/// The block in a request after the answer with this block.
fn replayed(content: Content) -> Value {
    let message = tool_message(vec![content]);
    let before = blocks(message.clone()).remove(0);
    assert_eq!(blocks(saved(&message)), std::slice::from_ref(&before));
    before
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_call() {
    let input = r#"{"query":"Azure Functions"}"#;
    let call = Content::mcp_call("mcp_call_123", "microsoft-learn", "search_docs", input);
    let expected = json!({"role": "assistant", "content": [{
        "type": "mcp_tool_use", "id": "mcp_call_123", "name": "search_docs",
        "server_name": "microsoft-learn", "input": {"query": "Azure Functions"},
    }]});
    assert_eq!(one(assistant(vec![call])), expected);
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_call_no_server_name() {
    let call = McpCall {
        call_id: "mcp_call_456".into(),
        tool_name: "list_files".into(),
        arguments: None,
        server_name: None,
    };
    let expected = json!({"role": "assistant", "content": [{
        "type": "mcp_tool_use", "id": "mcp_call_456", "name": "list_files", "server_name": "", "input": {},
    }]});
    assert_eq!(one(assistant(vec![call.into()])), expected);
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result() {
    let text = "Found 3 results for Azure Functions.";
    assert_eq!(result(Some(text.into())), text);
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result_none_output() {
    assert_eq!(result(None), "");
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result_content_list() {
    let image = Content::uri("https://example.com/a.png", Some("image/png")).unwrap();
    let output = ToolOutput::List(vec![
        Content::text("Found 3 results.").into(),
        json!({"type": "text", "text": "Second block."}).into(),
        image.into(),
    ]);
    let expected = json!([
        {"type": "text", "text": "Found 3 results."},
        {"type": "text", "text": "Second block."},
    ]);
    assert_eq!(result(Some(output)), expected);
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result_top_level_text_mapping() {
    let block = json!({"type": "text", "text": "top-level"});
    assert_eq!(result(Some(block.clone().into())), json!([block]));
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result_top_level_non_text_mapping() {
    let value = json!({"result": "ok", "count": 2});
    let written = result(Some(value.clone().into()));
    let read: Value = serde_json::from_str(written.as_str().unwrap()).unwrap();
    assert_eq!(read, value);
}

#[test]
fn test_parse_then_replay_anthropic_mcp_tool_result_list_content() {
    let block = replayed(content(result_block(Value::Null, "Result text")));
    assert_eq!(block["type"], "mcp_tool_result");
    assert_eq!(
        block["content"],
        json!([{"type": "text", "text": "Result text"}])
    );
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result_after_round_trip() {
    let output = vec![Content::text("round-trip output")];
    let block = replayed(Content::mcp_result("mcp_call_roundtrip", output));
    assert_eq!(block["type"], "mcp_tool_result");
    assert_eq!(
        block["content"],
        json!([{"type": "text", "text": "round-trip output"}])
    );
}

#[test]
fn test_parse_then_replay_anthropic_mcp_tool_result_preserves_is_error() {
    let block = replayed(content(result_block(json!(true), "failed result")));
    assert_eq!(
        block["content"],
        json!([{"type": "text", "text": "failed result"}])
    );
    assert_eq!(block["is_error"], true);
}

#[test]
fn test_process_stream_event_anthropic_mcp_tool_result_preserves_is_error() {
    let events = full_block(0, result_block(json!(true), "streamed failure"));
    let read = stream_blocks(&events, "end_turn");
    for contents in [read.parts(), read.contents()] {
        let block = replayed(contents[0].clone());
        assert_eq!(
            block["content"],
            json!([{"type": "text", "text": "streamed failure"}])
        );
        assert_eq!(block["is_error"], true);
    }
}

#[test]
fn test_parse_then_replay_anthropic_mcp_tool_result_preserves_false_after_persistence() {
    let block = replayed(content(result_block(json!(false), "Result text")));
    assert_eq!(block["is_error"], false);
}

#[test]
fn test_parse_then_replay_anthropic_mcp_tool_result_without_is_error() {
    let mut own = result_block(Value::Null, "result");
    own.as_object_mut().unwrap().remove("is_error");
    assert!(replayed(content(own)).get("is_error").is_none());
}

#[test]
fn test_prepare_message_for_anthropic_mcp_server_tool_result_is_error_optional() {
    for (is_error, expected) in [(json!(false), Some(json!(false))), (Value::Null, None)] {
        let block = replayed(content(result_block(is_error, "Result text")));
        assert_eq!(block.get("is_error"), expected.as_ref());
    }
}

#[test]
fn test_prepare_message_for_anthropic_rejects_unsupported_mcp_tool_result_output() {
    let outputs: [ToolOutput; 3] = [
        json!(12).into(),
        json!(true).into(),
        Content::text("single content").into(),
    ];
    for output in outputs {
        let message = tool_message(vec![Content::mcp_result("mcp_call", output)]);
        let error = write(&[message]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Content);
    }
}
