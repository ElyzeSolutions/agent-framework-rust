//! `test_types.py`, one module for each topic.

mod annotations;
mod approvals;
mod content_json;
mod copies;
mod function_call;
mod function_result;
mod media;
mod message;
mod provider_tools;
mod text_content;

use agent_framework_types::{Content, JsonMap};
use serde_json::Value;

/// Reads a content from JSON that `json!` made.
fn read(json: Value) -> Content {
    serde_json::from_value(json).unwrap()
}

/// Why this JSON is not a content.
fn read_error(json: Value) -> String {
    serde_json::from_value::<Content>(json)
        .unwrap_err()
        .to_string()
}

/// Writes a content to a text and reads it again.
fn reread(content: &Content) -> Content {
    serde_json::from_str(&serde_json::to_string(content).unwrap()).unwrap()
}

fn map(json: Value) -> JsonMap {
    serde_json::from_value(json).unwrap()
}
