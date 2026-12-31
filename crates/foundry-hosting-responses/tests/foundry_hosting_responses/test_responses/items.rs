//! Items that the caller and the store both have. Each case checks one of them.

use serde_json::{Value, json};

use crate::support::convert::{From, about_question, assert_read, read, refusal};

const SCREEN: &str = "data:image/png;base64,abc";
const MCP_ID: &str = "mcp_06b686e11f118cf40169f0e5badb3081979842929d5cf04920";

pub(super) fn output_message(from: From) {
    let item = json!({
        "type": "output_message", "role": "assistant", "id": "msg-1", "status": "completed",
        "content": [{"type": "output_text", "text": "hello"}],
    });
    assert_read(
        from,
        &item,
        "assistant",
        &json!([{"type": "text", "text": "hello"}]),
    );
}

pub(super) fn message_with_parts(from: From, texts: &[&str]) {
    let part = |text: &&str| json!({"type": "input_text", "text": text});
    let parts: Vec<Value> = texts.iter().map(part).collect();
    let item = json!({"type": "message", "role": "user", "content": parts});
    let content = |text: &&str| json!({"type": "text", "text": text});
    let contents: Vec<Value> = texts.iter().map(content).collect();
    assert_read(from, &item, "user", &json!(contents));
}

pub(super) fn function_call(from: From) {
    let item = json!({
        "type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\": \"NYC\"}",
        "status": "completed", "id": "fc-1",
    });
    let expected = json!([{
        "type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\": \"NYC\"}",
        "additional_properties": {"status": "completed", "openai": {"item_id": "fc-1"}, "fc_id": "fc-1"},
    }]);
    assert_read(from, &item, "assistant", &expected);
    let message = read(from, &item);
    assert_ne!(message["contents"][0]["informational_only"], true);
}

pub(super) fn function_call_output(from: From) {
    let item = json!({"type": "function_call_output", "call_id": "call_1", "output": "sunny"});
    let expected = json!([{"type": "function_result", "call_id": "call_1", "result": "sunny"}]);
    assert_read(from, &item, "tool", &expected);
}

/// A value that is no text comes to the model as JSON.
pub(super) fn function_call_output_as_json(from: From, output: &Value) {
    let item = json!({"type": "function_call_output", "call_id": "call_2", "output": output});
    let message = read(from, &item);
    let result = message["contents"][0]["result"].as_str().unwrap();
    assert_eq!(serde_json::from_str::<Value>(result).unwrap(), *output);
}

pub(super) fn function_call_output_without_call_id(from: From) {
    let item = json!({"type": "function_call_output", "output": "sunny"});
    assert!(refusal(from, &item).contains("call_id"));
}

pub(super) fn reasoning(from: From) {
    let item = json!({
        "type": "reasoning", "id": "r-1", "encrypted_content": "encrypted-reasoning",
        "summary": [{"type": "summary_text", "text": "thinking hard"}],
    });
    let expected = json!([{
        "type": "text_reasoning", "id": "r-1", "text": "thinking hard", "protected_data": "encrypted-reasoning",
    }]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn reasoning_no_summary(from: From) {
    let expected = json!([{"type": "text_reasoning", "id": "r-2", "text": null}]);
    assert_read(
        from,
        &json!({"type": "reasoning", "id": "r-2"}),
        "assistant",
        &expected,
    );
}

pub(super) fn mcp_call(from: From, output: Option<&str>) {
    let mut item = json!({
        "type": "mcp_call", "id": "mcp-1", "server_label": "my_server", "name": "search", "arguments": "{\"q\": \"test\"}",
    });
    let mut expected = vec![json!({
        "type": "mcp_server_tool_call", "call_id": "mcp-1", "server_name": "my_server", "tool_name": "search",
    })];
    if let Some(output) = output {
        item["output"] = json!(output);
        expected.push(json!({"type": "mcp_server_tool_result", "output": output}));
    }
    assert_read(from, &item, "assistant", &json!(expected));
}

pub(super) fn approval_request() {
    let item = json!({
        "type": "mcp_approval_request", "id": "apr-1", "server_label": "srv", "name": "dangerous_tool", "arguments": "{}",
    });
    let messages = about_question(&[item]);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["role"], "assistant");
    let content = &messages[0]["contents"][0];
    assert_eq!(content["type"], "function_approval_request");
    // The call is the one of the session, not the one of the item.
    assert_eq!(content["function_call"]["name"], "delete_file");
}

pub(super) fn approval_response() {
    let item =
        json!({"type": "mcp_approval_response", "approval_request_id": "apr-1", "approve": true});
    let messages = about_question(&[item]);
    let last = messages.last().unwrap();
    assert_eq!(last["role"], "user");
    let content = &last["contents"][0];
    assert_eq!(content["type"], "function_approval_response");
    assert_eq!(content["approved"], true);
}

pub(super) fn code_interpreter_call(from: From) {
    let item = json!({
        "type": "code_interpreter_call", "id": "ci-1", "status": "completed", "container_id": "c-1",
        "code": "print('hi')", "outputs": [],
    });
    let expected = json!([{"type": "code_interpreter_tool_call"}]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn image_generation_call(from: From) {
    let item = json!({"type": "image_generation_call", "id": "ig-1", "status": "completed"});
    let expected = json!([{"type": "image_generation_tool_call"}]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn shell_call(from: From) {
    let item = json!({
        "type": "shell_call", "id": "sc-1", "call_id": "call_sc", "status": "completed", "environment": {"type": "local"},
        "action": {"commands": ["ls", "-la"], "timeout_ms": 5000, "max_output_length": 1024},
    });
    let expected = json!([{
        "type": "shell_tool_call", "commands": ["ls", "-la"], "call_id": "call_sc", "timeout_ms": 5000, "max_output_length": 1024,
    }]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn shell_call_output(from: From) {
    let item = json!({
        "type": "shell_call_output", "call_id": "call_sc", "max_output_length": 1024,
        "output": [{"stdout": "file.txt", "stderr": "warning", "outcome": {"type": "exit", "exit_code": 3}}],
    });
    let expected = json!([{"type": "shell_tool_result", "call_id": "call_sc", "outputs": [
        {"stdout": "file.txt", "stderr": "warning", "exit_code": 3, "timed_out": false},
    ]}]);
    assert_read(from, &item, "tool", &expected);
}

pub(super) fn shell_call_output_with_timeout(from: From) {
    let item = json!({
        "type": "shell_call_output", "call_id": "call_timeout", "max_output_length": 1024,
        "output": [{"stdout": "partial", "stderr": "timeout details", "outcome": {"type": "timeout"}}],
    });
    let expected = json!([{"type": "shell_tool_result", "outputs": [
        {"stdout": "partial", "stderr": "timeout details", "exit_code": null, "timed_out": true},
    ]}]);
    assert_read(from, &item, "tool", &expected);
}

pub(super) fn local_shell_call(from: From) {
    let item = json!({
        "type": "local_shell_call", "id": "lsc-1", "call_id": "call_lsc", "status": "completed",
        "action": {"type": "exec", "command": ["echo", "hello"], "timeout_ms": 5000, "env": {}},
    });
    let expected = json!([{
        "type": "shell_tool_call", "commands": ["echo", "hello"], "timeout_ms": 5000,
    }]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn local_shell_call_output(from: From) {
    let item = json!({"type": "local_shell_call_output", "id": "lsco-1", "output": "hello\n"});
    assert_read(from, &item, "tool", &json!([{"type": "shell_tool_result"}]));
}

pub(super) fn file_search_call(from: From, results: Option<&Value>) {
    let mut item = json!({
        "type": "file_search_call", "id": "fs-1", "status": "completed", "queries": ["what is AI"],
    });
    let mut result = json!({});
    if let Some(results) = results {
        item["results"] = results.clone();
        result["results"] = results.clone();
    }
    let expected = json!([
        {"type": "search_tool_call", "tool_name": "file_search", "arguments": {"queries": ["what is AI"]}},
        {"type": "search_tool_result", "result": result},
    ]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn web_search_call(from: From) {
    let action = json!({"type": "search", "query": "test"});
    let item =
        json!({"type": "web_search_call", "id": "ws-1", "status": "completed", "action": action});
    let expected = json!([
        {"type": "search_tool_call", "tool_name": "web_search", "arguments": action},
        {"type": "search_tool_result", "result": {"action": action}},
    ]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn computer_call(from: From) {
    let item = json!({
        "type": "computer_call", "id": "cc-1", "call_id": "call_cc", "action": {"type": "click"},
        "pending_safety_checks": [], "status": "completed",
    });
    let format =
        json!({"openai": {"computer_action_format": "single"}, "computer_action_format": "single"});
    let expected = json!([{
        "type": "computer_tool_call", "id": "cc-1", "call_id": "call_cc", "actions": [{"type": "click"}],
        "additional_properties": format, "user_input_request": true,
    }]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn computer_call_output(from: From) {
    let item = json!({
        "type": "computer_call_output", "call_id": "call_cc",
        "output": {"type": "computer_screenshot", "image_url": SCREEN},
    });
    let expected = json!([{
        "type": "computer_tool_result", "call_id": "call_cc", "screenshot": {"type": "data", "uri": SCREEN},
    }]);
    assert_read(from, &item, "tool", &expected);
}

pub(super) fn custom_tool_call(from: From) {
    let item = json!({
        "type": "custom_tool_call", "call_id": "call_ct", "name": "my_tool", "input": "{\"key\": \"value\"}",
    });
    let expected = json!([{
        "type": "function_call", "name": "my_tool", "arguments": "{\"key\": \"value\"}",
        "informational_only": true, "hosted": true,
    }]);
    assert_read(from, &item, "assistant", &expected);
}

pub(super) fn custom_tool_call_output(from: From) {
    let item =
        json!({"type": "custom_tool_call_output", "call_id": "call_ct", "output": "result text"});
    let expected = json!([{"type": "function_result", "result": "result text"}]);
    assert_read(from, &item, "tool", &expected);
}

pub(super) fn custom_tool_call_output_of_mcp(from: From) {
    let item =
        json!({"type": "custom_tool_call_output", "call_id": MCP_ID, "output": "found 10 cats"});
    let expected = json!([{"type": "mcp_server_tool_result", "call_id": MCP_ID}]);
    assert_read(from, &item, "tool", &expected);
}

pub(super) fn apply_patch_call(from: From) {
    let operation = json!({"type": "update_file", "path": "file.py", "diff": "+ new line"});
    let item = json!({
        "type": "apply_patch_call", "id": "ap-1", "call_id": "call_ap", "status": "completed", "operation": operation,
    });
    let expected = json!([{
        "type": "function_call", "name": "apply_patch", "informational_only": true, "hosted": true,
    }]);
    assert_read(from, &item, "assistant", &expected);
    let message = read(from, &item);
    let arguments = message["contents"][0]["arguments"].as_str().unwrap();
    assert_eq!(serde_json::from_str::<Value>(arguments).unwrap(), operation);
}

pub(super) fn apply_patch_call_output(from: From) {
    let item = json!({
        "type": "apply_patch_call_output", "id": "apo-1", "call_id": "call_ap", "status": "completed", "output": "patch applied",
    });
    let expected = json!([{"type": "function_result", "result": "patch applied"}]);
    assert_read(from, &item, "tool", &expected);
}

pub(super) fn unsupported_type(from: From, text: &str) {
    assert_eq!(refusal(from, &json!({"type": "some_unknown_type"})), text);
}
