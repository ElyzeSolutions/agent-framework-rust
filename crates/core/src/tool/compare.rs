//! Compares the arguments of two calls.

use agent_framework_types::JsonMap;
use serde_json::Value;

/// True when both have the same names with the same values. A person approved one of them, so the test is exact: `1`, `1.0`, `true` and
/// `"1"` are four different values. The order of the names does not count, the order in a list does.
#[must_use]
pub fn same_arguments(one: &JsonMap, other: &JsonMap) -> bool {
    one.len() == other.len()
        && one
            .iter()
            .all(|(name, value)| other.get(name).is_some_and(|other| is_same(value, other)))
}

fn is_same(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => same_arguments(one, other),
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .zip(other)
                    .all(|(one, other)| is_same(one, other))
        }
        // `0.0` and `-0.0` are equal numbers and two different values.
        (Value::Number(one), Value::Number(other)) if one.is_f64() && other.is_f64() => {
            one.as_f64().map(f64::to_bits) == other.as_f64().map(f64::to_bits)
        }
        _ => one == other,
    }
}
