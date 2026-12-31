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

/// A range can be larger than each integer, and an integer can have more digits than a float.
#[test]
fn whole_numbers_stay_exact_or_are_refused() {
    let all = NumberRange::whole(f64::MIN, f64::MAX);
    let exact = [i64::MIN, -9_007_199_254_740_993, i64::MAX];
    let vector = Vector::I64(exact.to_vec());
    assert_eq!(all.encode(&vector, "A store").unwrap(), json!(exact));
    let vector = Vector::U64(vec![0, u64::MAX]);
    assert_eq!(
        all.encode(&vector, "A store").unwrap(),
        json!([0, u64::MAX])
    );
    let vector = Vector::F64(vec![
        -9_223_372_036_854_775_808.0,
        9_223_372_036_854_775_808.0,
    ]);
    assert_eq!(
        all.encode(&vector, "A store").unwrap(),
        json!([i64::MIN, 9_223_372_036_854_775_808_u64])
    );
    for number in [1e20, -1e19, 18_446_744_073_709_551_616.0] {
        let error = all.encode(&Vector::F64(vec![number]), "A store");
        let error = error.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{number}");
        assert!(error.message().contains("64 bit"), "{error}");
    }
    // As a float this integer is the limit itself.
    let range = NumberRange::whole(0.0, 9_007_199_254_740_992.0);
    let vector = Vector::I64(vec![9_007_199_254_740_993]);
    let error = range.encode(&vector, "A store").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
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
