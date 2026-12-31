//! JSON as a value of `OpenTelemetry`.

use opentelemetry::Key;
use opentelemetry::logs::AnyValue;
use serde_json::Value;

/// The value with its structure. `OpenTelemetry` for Rust has no value for `null`: a field with it is left out, and in a list it is the
/// text `null`, so the other items keep their places.
pub(crate) fn of(value: Value) -> AnyValue {
    match value {
        Value::Null => AnyValue::from("null"),
        Value::Bool(is) => AnyValue::from(is),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => AnyValue::from(whole),
            None => match number.as_f64() {
                Some(number) => AnyValue::from(number),
                None => AnyValue::from(number.to_string()),
            },
        },
        Value::String(text) => AnyValue::from(text),
        Value::Array(items) => items.into_iter().map(of).collect(),
        Value::Object(fields) => fields
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (Key::from(name), of(value)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_body_keeps_its_structure() {
        let body = of(json!({
            "text": "a", "whole": 3, "part": 0.5, "is": true, "big": u64::MAX, "none": null,
            "list": [1, null, {"x": "y"}],
        }));
        let AnyValue::Map(fields) = body else {
            panic!("an object is a map")
        };
        assert_eq!(fields.len(), 6);
        let field = |name: &'static str| fields.get(&Key::from_static_str(name)).unwrap();
        assert_eq!(field("text"), &AnyValue::from("a"));
        assert_eq!(field("whole"), &AnyValue::Int(3));
        assert_eq!(field("part"), &AnyValue::Double(0.5));
        assert_eq!(field("is"), &AnyValue::Boolean(true));
        assert!(matches!(field("big"), AnyValue::Double(_)));
        let inner: AnyValue = [("x", "y")].into_iter().collect();
        let list = [AnyValue::Int(1), AnyValue::from("null"), inner];
        assert_eq!(field("list"), &AnyValue::ListAny(Box::new(list.into())));
    }
}
