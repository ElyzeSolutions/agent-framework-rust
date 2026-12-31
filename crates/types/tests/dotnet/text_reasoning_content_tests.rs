//! `Contents/TextReasoningContentTests.cs`

use agent_framework_types::{Content, ReasoningContent};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "text_reasoning",
        "text": "reasoning text",
        "protected_data": "protected",
    })
}

#[test]
fn serialization_roundtrips() {
    let reasoning = ReasoningContent {
        text: Some("reasoning text".to_owned()),
        protected_data: Some("protected".to_owned()),
        ..ReasoningContent::default()
    };
    is_content(reasoning.into(), saved());
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let reasoning = read.as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("reasoning text"));
    assert_eq!(reasoning.protected_data.as_deref(), Some("protected"));
}
