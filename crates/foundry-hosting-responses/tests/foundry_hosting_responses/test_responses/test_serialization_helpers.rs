//! Results of a tool as a text.

use serde_json::{Value, json};

use super::tracker::run;
use crate::support::{content, of_type};

/// The output of an MCP call with this result.
fn output(result: Value) -> String {
    let call = content(json!({
        "type": "mcp_server_tool_call", "call_id": "mcp_1", "tool_name": "find", "server_name": "docs",
        "arguments": "{}",
    }));
    let result = json!({"type": "mcp_server_tool_result", "call_id": "mcp_1", "output": result});
    let (events, _) = run(&[call, content(result)]);
    let done = of_type(&events, "response.output_item.done");
    done[0]["item"]["output"].as_str().unwrap().to_owned()
}

#[test]
fn test_stringify_mcp_output_extracts_only_text_content_mappings() {
    assert_eq!(output(json!({"text": "ok"})), "ok");
    let noted = json!({"type": "text", "text": "ok", "annotations": {"priority": 0}});
    assert_eq!(output(noted), "ok");
    let other = json!({"text": "ok", "count": 0});
    let text: Value = serde_json::from_str(&output(other.clone())).unwrap();
    assert_eq!(text, other);
    let two = json!([{"type": "text", "text": "first"}, {"text": "second"}]);
    assert_eq!(output(two), "firstsecond");
}
