//! Compares JSON values without rounding.

use std::cmp::Ordering;

use serde_json::{Number, Value};

/// Equal by the rules of filters: a bool is never equal to a number, and `1` is equal to `1.0`.
pub(crate) fn json_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => compare_numbers(left, right).is_eq(),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| json_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, left)| right.get(key).is_some_and(|right| json_equal(left, right)))
        }
        _ => left == right,
    }
}

/// Compares two numbers. A big integer keeps all its digits, also against a float.
pub(crate) fn compare_numbers(left: &Number, right: &Number) -> Ordering {
    let whole = |number: &Number| {
        let signed = number.as_i64().map(i128::from);
        signed.or_else(|| number.as_u64().map(i128::from))
    };
    let float = |number: &Number| number.as_f64().unwrap_or(0.0);
    match (whole(left), whole(right)) {
        (Some(left), Some(right)) => left.cmp(&right),
        // Adding zero makes `0.0` of `-0.0`.
        (None, None) => (float(left) + 0.0).total_cmp(&(float(right) + 0.0)),
        (Some(left), None) => compare_whole(left, float(right)),
        (None, Some(right)) => compare_whole(right, float(left)).reverse(),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the float is inside of the range, and its part after the point is compared on its own"
)]
pub(crate) fn compare_whole(whole: i128, float: f64) -> Ordering {
    // All integers of JSON are far inside of this range.
    if float.abs() >= 1e30 {
        return 0.0_f64.total_cmp(&float);
    }
    let floor = float.floor();
    whole.cmp(&(floor as i128)).then(if float > floor {
        Ordering::Less
    } else {
        Ordering::Equal
    })
}
