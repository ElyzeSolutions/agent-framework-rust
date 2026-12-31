use agent_framework_core::embedding::Embedding;
use agent_framework_core::embedding::Vector;
use serde_json::{Value, json};

/// .NET writes a whole number without a point. Both forms are the same number in JSON.
fn check(vector: Vector, kind: &str, written: &Value) {
    let embedding = Embedding::new(vector);
    let json = serde_json::to_string(&embedding).unwrap();
    assert_eq!(serde_json::from_str::<Embedding>(&json).unwrap(), embedding);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["$type"], kind);
    if written.is_string() {
        assert_eq!(json["vector"], *written);
    }
    let of_dotnet = json!({"$type": kind, "vector": written});
    let read: Embedding = serde_json::from_value(of_dotnet).unwrap();
    assert_eq!(read, embedding);
}

#[test]
fn embedding_byte_serialization_roundtrips() {
    check(Vector::U8(vec![1, 2, 3]), "uint8", &json!("AQID"));
}

#[test]
fn embedding_s_byte_serialization_roundtrips() {
    check(Vector::I8(vec![1, 2, 3]), "int8", &json!([1, 2, 3]));
}

#[test]
fn embedding_half_serialization_roundtrips() {
    check(
        Vector::F16(vec![1.0, 2.0, 3.0]),
        "float16",
        &json!([1, 2, 3]),
    );
}

#[test]
fn embedding_single_serialization_roundtrips() {
    check([1.0_f32, 2.0, 3.0].into(), "float32", &json!([1, 2, 3]));
}

#[test]
fn embedding_double_serialization_roundtrips() {
    check([1.0_f64, 2.0, 3.0].into(), "float64", &json!([1, 2, 3]));
}

#[test]
fn json_deserialization_known_payload() {
    let payload = r#"{
        "$type": "float32",
        "vector": [1.0, 2.0, 3.0],
        "createdAt": "2024-01-01T00:00:00+00:00",
        "modelId": "text-embedding-ada-002",
        "additionalProperties": {"key": "val"}
    }"#;
    let embedding: Embedding = serde_json::from_str(payload).unwrap();
    assert_eq!(embedding.vector, [1.0_f32, 2.0, 3.0].into());
    let created_at = embedding.created_at.as_deref();
    assert_eq!(created_at, Some("2024-01-01T00:00:00+00:00"));
    assert_eq!(embedding.model.as_deref(), Some("text-embedding-ada-002"));
    assert_eq!(embedding.additional_properties["key"], "val");
}
