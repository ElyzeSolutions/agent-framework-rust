//! `Contents/ToolResultContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{from_value, json};

use crate::support::{come_back, results};

#[test]
fn serialization_derived_types_roundtrips() {
    come_back(&results());
}

/// Python has no general result. A result of the provider can have only its id.
#[test]
fn json_deserialization_known_payload() {
    let saved = json!({"type": "code_interpreter_tool_result", "call_id": "tr1",
        "additional_properties": {"key": "val"}});
    let read: Content = from_value(saved).unwrap();
    let ContentKind::CodeInterpreterResult(result) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(result.call_id.as_deref(), Some("tr1"));
    assert_eq!(result.outputs, None);
    assert_eq!(read.additional_properties["key"], "val");
}
