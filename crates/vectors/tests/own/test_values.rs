//! What several stores check before they write.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::{NumberRange, has_type, json_length};
use agent_framework_vectors::{FieldType, Vector};
use serde_json::json;

#[test]
fn a_number_must_fit_the_field_of_the_database() {
    let whole = Vector::from([1.0_f32, 0.0, -3.0]);
    assert_eq!(
        NumberRange::INT8.encode(&whole, "A store").unwrap(),
        json!([1, 0, -3])
    );
    assert_eq!(
        NumberRange::FLOAT32.encode(&whole, "A store").unwrap(),
        json!([1.0, 0.0, -3.0])
    );
    for (range, vector, kind) in [
        (NumberRange::UINT8, whole, ErrorKind::InvalidValue),
        (
            NumberRange::INT8,
            Vector::from([0.5_f32]),
            ErrorKind::InvalidType,
        ),
        (
            NumberRange::FLOAT32,
            Vector::from([f32::NAN]),
            ErrorKind::InvalidValue,
        ),
        (
            NumberRange::FLOAT32,
            Vector::source("a text"),
            ErrorKind::InvalidType,
        ),
    ] {
        let error = range.encode(&vector, "A store").unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains("A store"), "{error}");
    }
}

#[test]
fn a_value_has_the_form_of_its_type() {
    let texts = FieldType::list_of(FieldType::Text);
    for (value, ty, expected) in [
        (json!(null), FieldType::Integer, true),
        (json!(1.0), FieldType::Integer, false),
        (json!(1), FieldType::Float, true),
        (json!(1), FieldType::Bool, false),
        (json!({ "a": 1 }), FieldType::Json, true),
        (json!("a"), texts.clone(), false),
        (json!(["a"]), texts, true),
        (json!("not a uuid"), FieldType::Uuid, false),
        (json!(5), FieldType::DateTime, false),
    ] {
        assert_eq!(has_type(&value, &ty), expected, "{value} as {ty}");
    }
}

#[test]
fn the_length_is_the_length_of_the_text() {
    for value in [json!(null), json!({ "a": ["é\n", 1.5, true] })] {
        assert_eq!(json_length(&value).unwrap(), value.to_string().len());
    }
}
