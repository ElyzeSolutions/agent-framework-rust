//! Tools of MCP servers that the service calls.

use agent_framework_core::types::{Arguments, Content, ContentKind, McpCall, McpResult};
use serde_json::{Value, json};

use crate::answers::{added, contents, done, only, to_json, update};

fn call(content: &Content) -> &McpCall {
    match &content.kind {
        ContentKind::McpCall(call) => call,
        other => panic!("{other:?}"),
    }
}

fn result(content: &Content) -> &McpResult {
    match &content.kind {
        ContentKind::McpResult(result) => result,
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_parse_response_from_openai_with_mcp_server_tool_result() {
    let contents = contents(json!([{
        "type": "mcp_call",
        "id": "mcp_call_123",
        "name": "get_data",
        "arguments": r#"{"key":"value"}"#,
        "server_label": "TestServer",
        "output": "MCP result",
    }]));
    assert_eq!(contents.len(), 2);
    let (call, result) = (call(&contents[0]), result(&contents[1]));
    assert_eq!(call.call_id, "mcp_call_123");
    assert_eq!(call.tool_name, "get_data");
    assert_eq!(call.server_name.as_deref(), Some("TestServer"));
    assert_eq!(result.call_id, "mcp_call_123");
    assert_eq!(
        call.arguments,
        Some(Arguments::Text(r#"{"key":"value"}"#.into()))
    );
    let part = json!({"type": "text", "text": "MCP result", "additional_properties": {}});
    assert_eq!(to_json(&contents[1])["output"], json!([part]));
}

#[test]
fn test_parse_chunk_from_openai_with_mcp_call_added_defers_result() {
    let update = update(added(&json!({
        "type": "mcp_call",
        "id": "mcp_call_456",
        "call_id": "call_456",
        "name": "fetch_resource",
        "server_label": "ResourceServer",
        "arguments": {"resource_id": "123"},
        "output": null,
    })));
    let call = call(only(&update.contents));
    assert_eq!(call.call_id, "mcp_call_456");
    assert_eq!(call.tool_name, "fetch_resource");
}

/// Reads the end of a call, and checks its result.
fn check_done(item: Value, call_id: &str, output: Option<&str>) {
    let update = update(done(&item));
    let content = only(&update.contents);
    assert_eq!(result(content).call_id, call_id);
    match output {
        Some(text) => {
            let part = json!({"type": "text", "text": text, "additional_properties": {}});
            assert_eq!(to_json(content)["output"], json!([part]));
        }
        None => assert_eq!(result(content).output, None),
    }
    assert_eq!(content.raw.get::<Value>(), Some(&item));
}

#[test]
fn test_parse_chunk_from_openai_with_mcp_output_item_done() {
    let output = "The weather in Seattle is 72F and sunny.";
    let item = json!({"type": "mcp_call", "id": "mcp_call_456", "output": output});
    check_done(item, "mcp_call_456", Some(output));
}

#[test]
fn test_parse_chunk_from_openai_with_mcp_output_item_done_no_output() {
    let item = json!({"type": "mcp_call", "id": "mcp_call_789", "output": null});
    check_done(item, "mcp_call_789", None);
}

#[test]
fn test_parse_chunk_from_openai_with_mcp_output_item_done_call_id_fallback() {
    let item = json!({
        "type": "mcp_call",
        "call_id": "mcp_fallback_123",
        "output": "fallback result",
    });
    check_done(item, "mcp_fallback_123", Some("fallback result"));
}

#[test]
fn test_parse_chunk_from_openai_with_mcp_output_item_done_no_id_fallback() {
    let item = json!({"type": "mcp_call", "output": "some result"});
    check_done(item, "", Some("some result"));
}

fn check_approval(contents: &[Content], id: &str, name: &str, arguments: Value) {
    let request = only(contents).as_approval_request().unwrap();
    assert_eq!(request.id, id);
    let call = request.function_call.as_function_call().unwrap();
    assert_eq!(call.name, name);
    let Value::Object(arguments) = arguments else {
        panic!("{arguments}")
    };
    assert_eq!(call.arguments, Some(Arguments::Map(arguments)));
    let props = &request.function_call.additional_properties;
    assert_eq!(props["server_label"], "My_MCP");
}

#[test]
fn test_parse_response_from_openai_with_mcp_approval_request() {
    let contents = contents(json!([{
        "type": "mcp_approval_request",
        "id": "approval-1",
        "name": "do_sensitive_action",
        "arguments": {"arg": 1},
        "server_label": "My_MCP",
    }]));
    check_approval(
        &contents,
        "approval-1",
        "do_sensitive_action",
        json!({"arg": 1}),
    );
}

#[test]
fn test_parse_chunk_from_openai_with_mcp_approval_request() {
    let update = update(added(&json!({
        "type": "mcp_approval_request",
        "id": "approval-stream-1",
        "name": "do_stream_action",
        "arguments": {"x": 2},
        "server_label": "My_MCP",
    })));
    check_approval(
        &update.contents,
        "approval-stream-1",
        "do_stream_action",
        json!({"x": 2}),
    );
}
