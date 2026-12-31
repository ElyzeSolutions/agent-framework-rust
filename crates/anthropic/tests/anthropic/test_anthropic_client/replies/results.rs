//! What the tools of the service gave back.

use agent_framework_core::types::{Content, ContentKind, McpResult, ShellOutput, ToolOutput};
use serde_json::{Value, json};

use crate::answers::content;
use crate::requests::{assistant, saved, write};

/// A result block with this content.
fn result(kind: &str, call_id: &str, inside: Value) -> Content {
    content(json!({"type": kind, "tool_use_id": call_id, "content": inside}))
}

fn mcp(inside: Value) -> McpResult {
    let content = result("mcp_tool_result", "call_123", inside);
    let ContentKind::McpResult(result) = content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(result.call_id, "call_123");
    result
}

fn only_text(result: &McpResult) -> Option<&str> {
    let ToolOutput::List(all) = result.output.as_ref()? else {
        return None;
    };
    match all.as_slice() {
        [ToolOutput::Content(one)] => one.as_text(),
        _ => None,
    }
}

#[test]
fn test_parse_contents_mcp_tool_result_list_content() {
    let result = mcp(json!([{"type": "text", "text": "Result text"}]));
    assert_eq!(only_text(&result), Some("Result text"));
}

#[test]
fn test_parse_contents_mcp_tool_result_string_content() {
    let result = mcp("Simple string result".into());
    assert_eq!(only_text(&result), Some("Simple string result"));
}

#[test]
fn test_parse_contents_mcp_tool_result_object_content() {
    let result = mcp(json!({"type": "text", "text": "Object content"}));
    assert_eq!(only_text(&result), Some("Object content"));
}

#[test]
fn test_server_tool_result_survives_message_round_trip() {
    let page = json!({
        "type": "web_fetch_result", "url": "https://example.com", "content": {
            "type": "document", "source": {"type": "text", "media_type": "text/plain", "data": "Example"},
        },
    });
    let hits = json!([{
        "type": "web_search_result", "url": "https://example.com", "title": "Example",
        "encrypted_content": "opaque", "page_age": "today",
    }]);
    for (kind, call_id, inside) in [
        ("web_search_tool_result", "srvtoolu_search", hits),
        ("web_fetch_tool_result", "srvtoolu_fetch", page),
    ] {
        let block = json!({
            "type": kind, "tool_use_id": call_id, "content": inside, "caller": {"type": "direct"},
        });
        let parsed = content(block.clone());
        assert!(parsed.as_function_result().is_some());
        let replay = write(&[saved(&assistant(vec![parsed]))]).unwrap();
        assert_eq!(replay, [json!({"role": "assistant", "content": [block]})]);
    }
}

fn code(inside: Value) -> Vec<Content> {
    let content = result("code_execution_tool_result", "call_code", inside);
    let ContentKind::CodeInterpreterResult(result) = content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(result.call_id.as_deref(), Some("call_code"));
    result.outputs.unwrap_or_default()
}

fn is_error(content: &Content, text: &str) -> bool {
    let error = content.as_error();
    error.is_some_and(|error| error.message.as_deref() == Some(text))
}

fn file(content: &Content) -> Option<&str> {
    match &content.kind {
        ContentKind::HostedFile(file) => Some(&file.file_id),
        _ => None,
    }
}

#[test]
fn test_parse_code_execution_result_with_error() {
    let outputs = code(json!({
        "type": "code_execution_tool_result_error", "error_code": "execution_time_exceeded",
    }));
    assert!(outputs.len() == 1 && is_error(&outputs[0], "execution_time_exceeded"));
}

#[test]
fn test_parse_code_execution_result_with_stdout() {
    let outputs = code(json!({"stdout": "Hello, world!", "stderr": null, "content": []}));
    assert_eq!(
        (outputs.len(), outputs[0].as_text()),
        (1, Some("Hello, world!"))
    );
}

#[test]
fn test_parse_code_execution_result_with_stderr() {
    let outputs = code(json!({"stdout": null, "stderr": "Warning message", "content": []}));
    assert!(outputs.len() == 1 && is_error(&outputs[0], "Warning message"));
}

#[test]
fn test_parse_code_execution_result_with_files() {
    let outputs =
        code(json!({"stdout": null, "stderr": null, "content": [{"file_id": "file_123"}]}));
    assert_eq!((outputs.len(), file(&outputs[0])), (1, Some("file_123")));
}

fn bash(call_id: &str, inside: Value) -> Vec<Content> {
    let content = result("bash_code_execution_tool_result", call_id, inside);
    let ContentKind::ShellResult(result) = content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(result.call_id.as_deref(), Some(call_id));
    result.outputs.unwrap_or_default()
}

fn output(content: &Content) -> &ShellOutput {
    match &content.kind {
        ContentKind::ShellOutput(output) => output,
        _ => panic!("{content:?}"),
    }
}

#[test]
fn test_parse_bash_execution_result_with_stdout() {
    let outputs = bash(
        "call_bash2",
        json!({"stdout": "Output text", "stderr": null, "return_code": 0, "content": []}),
    );
    assert_eq!(outputs.len(), 1);
    let expected = ShellOutput {
        stdout: Some("Output text".into()),
        exit_code: Some(0),
        timed_out: Some(false),
        ..ShellOutput::default()
    };
    assert_eq!(output(&outputs[0]), &expected);
}

#[test]
fn test_parse_bash_execution_result_with_stderr() {
    let outputs = bash(
        "call_bash3",
        json!({"stdout": null, "stderr": "Error output", "return_code": 1, "content": []}),
    );
    let output = output(&outputs[0]);
    assert_eq!(
        (output.stderr.as_deref(), output.exit_code),
        (Some("Error output"), Some(1))
    );
}

#[test]
fn test_parse_bash_execution_result_with_error() {
    let outputs = bash(
        "call_bash_err",
        json!({
            "type": "bash_code_execution_tool_result_error", "error_code": "execution_time_exceeded",
        }),
    );
    let output = output(&outputs[0]);
    assert_eq!(output.stderr.as_deref(), Some("execution_time_exceeded"));
    assert_eq!(output.timed_out, Some(true));
}

#[test]
fn test_parse_bash_execution_result_with_files() {
    let outputs = bash(
        "call_bash4",
        json!({
            "stdout": "Output text", "stderr": null, "return_code": 0, "content": [{"file_id": "file_456"}],
        }),
    );
    let files: Vec<_> = outputs.iter().filter_map(file).collect();
    assert_eq!(files, ["file_456"]);
}

/// The only part of the result of the text editor.
fn editor(inside: Value) -> Content {
    let content = result(
        "text_editor_code_execution_tool_result",
        "call_editor",
        inside,
    );
    let result = content.as_function_result().unwrap();
    let items = result.items.clone().unwrap();
    let [item] = <[_; 1]>::try_from(items).unwrap();
    item
}

#[test]
fn test_parse_text_editor_result_error() {
    let part = editor(json!({
        "type": "text_editor_code_execution_tool_result_error", "error_code": "file_not_found",
        "error_message": "File not found",
    }));
    assert!(is_error(&part, "File not found"));
}

#[test]
fn test_parse_text_editor_result_view() {
    let part = editor(json!({
        "type": "text_editor_code_execution_view_result", "file_type": "text", "content": "File content",
        "start_line": 10, "num_lines": 5, "total_lines": 40,
    }));
    assert_eq!(part.as_text(), Some("File content"));
    assert_eq!(part.annotations.unwrap().len(), 1);
}

#[test]
fn test_parse_text_editor_result_str_replace() {
    let part = editor(json!({
        "type": "text_editor_code_execution_str_replace_result", "old_start": 5, "old_lines": 3,
        "new_start": 5, "new_lines": 4, "lines": ["line1", "line2", "line3", "line4"],
    }));
    assert_eq!(part.as_text(), Some("line1\nline2\nline3\nline4"));
    assert_eq!(part.annotations.unwrap().len(), 2);
}

#[test]
fn test_parse_text_editor_result_file_create() {
    let part = editor(json!({
        "type": "text_editor_code_execution_create_result", "is_file_update": false,
    }));
    assert_eq!(part.as_text(), Some("File update: False"));
}
