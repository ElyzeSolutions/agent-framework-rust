use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::ErrorKind;
use serde_json::json;

/// -1 is not a number of the type in Rust.
#[test]
fn invalid_args_throws() {
    let error = EmbeddingOptions::new().dimensions(0).check().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    EmbeddingOptions::new().dimensions(1).check().unwrap();
}

#[test]
fn json_serialization_roundtrips() {
    let options = EmbeddingOptions::new()
        .model("model")
        .dimensions(1536)
        .with("key", "value");
    let json = serde_json::to_string(&options).unwrap();
    let read: EmbeddingOptions = serde_json::from_str(&json).unwrap();
    assert_eq!(read, options);
    assert_eq!(read.additional_properties["key"], "value");
}

#[test]
fn json_deserialization_known_payload() {
    let payload = json!({
        "dimensions": 1536,
        "modelId": "text-embedding-ada-002",
        "additionalProperties": {"key": "val"},
    });
    let expected = EmbeddingOptions::new()
        .model("text-embedding-ada-002")
        .dimensions(1536)
        .with("key", "val");
    let read: EmbeddingOptions = serde_json::from_value(payload).unwrap();
    assert_eq!(read, expected);
}
