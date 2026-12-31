//! `Contents/McpServerToolCallContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "mcp_server_tool_call",
        "call_id": "call1",
        "tool_name": "myTool",
        "server_name": "myServer",
        "arguments": {"arg1": "value1"},
    })
}

#[test]
fn serialization_roundtrips() {
    let arguments = json!({"arg1": "value1"}).as_object().unwrap().clone();
    let call = Content::mcp_call("call1", "myServer", "myTool", arguments);
    is_content(call, saved());
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let ContentKind::McpCall(call) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(call.call_id, "call1");
    assert_eq!(call.tool_name, "myTool");
    assert_eq!(call.server_name.as_deref(), Some("myServer"));
    assert_eq!(read.arguments().unwrap().to_map()["arg1"], "value1");
}
