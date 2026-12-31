//! `Contents/ImageGenerationToolCallContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{from_value, json};

use crate::support::is_content;

#[test]
fn serialization_roundtrips() {
    let saved = json!({"type": "image_generation_tool_call", "image_id": "img123"});
    is_content(Content::image_generation_call("img123"), saved);
}

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({"type": "image_generation_tool_call", "image_id": "img-call1",
        "additional_properties": {"key": "val"}});
    let read: Content = from_value(saved).unwrap();
    let ContentKind::ImageGenerationCall(call) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(call.image_id.as_deref(), Some("img-call1"));
    assert_eq!(read.additional_properties["key"], "val");
}
