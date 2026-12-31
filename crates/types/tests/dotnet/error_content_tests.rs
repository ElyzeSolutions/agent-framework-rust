//! `Contents/ErrorContentTests.cs`

use agent_framework_types::{Content, ErrorContent};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "error",
        "message": "Error occurred",
        "error_code": "ERR001",
        "error_details": "Something went wrong",
    })
}

#[test]
fn json_serialization_should_serialize_and_deserialize_correctly() {
    let error = ErrorContent {
        message: Some("Error occurred".to_owned()),
        error_code: Some("ERR001".to_owned()),
        error_details: Some("Something went wrong".to_owned()),
    };
    is_content(error.into(), saved());
}

#[test]
fn json_deserialization_known_payload() {
    let mut saved = saved();
    saved["additional_properties"] = json!({"severity": "high"});
    let read: Content = from_value(saved).unwrap();
    let error = read.as_error().unwrap();
    assert_eq!(error.message.as_deref(), Some("Error occurred"));
    assert_eq!(error.error_code.as_deref(), Some("ERR001"));
    assert_eq!(error.error_details.as_deref(), Some("Something went wrong"));
    assert_eq!(read.additional_properties["severity"], "high");
}
