//! The form of the answer.

use agent_framework_core::types::{ErrorKind, Result};
use serde_json::{Value, json};

use crate::requests::{client, hello, open};

/// The field `text` for these open options.
fn text(options: Value) -> Result<Value> {
    let body = client().prepare(&hello(open(options)))?;
    Ok(body.fields["text"].clone())
}

pub(super) fn format(format: &Value) -> Value {
    let text = text(json!({"response_format": format})).unwrap();
    text["format"].clone()
}

fn assert_refused(options: Value, reason: &str) {
    let error = text(options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains(reason), "{error}");
}

#[test]
fn test_response_format_with_conflicting_definitions() {
    let own = json!({
        "type": "json_schema",
        "format": {"type": "json_schema", "name": "Test", "schema": {}},
    });
    let text = json!({"format": {"type": "json_object"}});
    let options = json!({"response_format": own, "text": text});
    assert_refused(options, "Conflicting response_format definitions");
}

#[test]
fn test_response_format_json_object_type() {
    let format = format(&json!({"type": "json_object"}));
    assert_eq!(format, json!({"type": "json_object"}));
}

#[test]
fn test_response_format_text_type() {
    assert_eq!(format(&json!({"type": "text"})), json!({"type": "text"}));
}

#[test]
fn test_response_format_with_format_key() {
    let inner = json!({"type": "json_schema", "name": "MySchema", "schema": {"type": "object"}});
    assert_eq!(format(&json!({"format": inner})), inner);
}

#[test]
fn test_response_format_unsupported_type() {
    let options = json!({"response_format": {"type": "unsupported_format"}});
    assert_refused(options, "Unsupported response_format");
}

/// Python names its own type here: a Pydantic model.
#[test]
fn test_response_format_invalid_type() {
    let options = json!({"response_format": "invalid"});
    assert_refused(options, "response_format must be a");
}
