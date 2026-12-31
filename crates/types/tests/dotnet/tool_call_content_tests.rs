//! `Contents/ToolCallContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{from_value, json};

use crate::support::{calls, come_back};

#[test]
fn serialization_derived_types_roundtrips() {
    come_back(&calls());
}

/// Python has no general call. A call that the provider ran can have only its id.
#[test]
fn json_deserialization_known_payload() {
    let saved = json!({"type": "code_interpreter_tool_call", "call_id": "tc1",
        "additional_properties": {"key": "val"}});
    let read: Content = from_value(saved).unwrap();
    let ContentKind::CodeInterpreterCall(call) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(call.call_id.as_deref(), Some("tc1"));
    assert_eq!(call.inputs, None);
    assert_eq!(read.additional_properties["key"], "val");
}
