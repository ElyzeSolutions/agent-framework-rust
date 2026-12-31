//! Compares the metadata of the list with the metadata of the file.

use agent_framework_core::types::JsonMap;
use serde_json::{Number, Value};

/// The first place where two objects differ, as JSON pointer.
pub(super) fn difference(listed: &JsonMap, found: &JsonMap) -> Option<String> {
    let mut path = String::new();
    differs_in(listed, found, &mut path).then_some(path)
}

/// Writes the place into `path` when something differs. Else `path` is as before.
fn differs(listed: &Value, found: &Value, path: &mut String) -> bool {
    match (listed, found) {
        (Value::Object(listed), Value::Object(found)) => differs_in(listed, found, path),
        (Value::Array(listed), Value::Array(found)) => {
            for (index, (listed, found)) in listed.iter().zip(found).enumerate() {
                if is_below(path, &index.to_string(), |path| {
                    differs(listed, found, path)
                }) {
                    return true;
                }
            }
            let shorter = listed.len().min(found.len()).to_string();
            listed.len() != found.len() && is_below(path, &shorter, |_| true)
        }
        (Value::Number(listed), Value::Number(found)) => !is_same_number(listed, found),
        (listed, found) => listed != found,
    }
}

fn differs_in(listed: &JsonMap, found: &JsonMap, path: &mut String) -> bool {
    for (key, value) in found {
        let is_different = is_below(path, key, |path| {
            listed
                .get(key)
                .is_none_or(|listed| differs(listed, value, path))
        });
        if is_different {
            return true;
        }
    }
    let missing = listed.keys().find(|key| !found.contains_key(*key));
    missing.is_some_and(|key| is_below(path, key, |_| true))
}

/// Looks one level deeper, and comes back when nothing differs there.
fn is_below(path: &mut String, name: &str, look: impl FnOnce(&mut String) -> bool) -> bool {
    let length = path.len();
    path.push('/');
    path.push_str(&name.replace('~', "~0").replace('/', "~1"));
    let is_different = look(path);
    if !is_different {
        path.truncate(length);
    }
    is_different
}

/// `1` and `1.0` are the same number. Whole numbers are compared exactly, the others as 64-bit floats.
fn is_same_number(a: &Number, b: &Number) -> bool {
    let whole = |number: &Number| {
        let whole = number.as_i64().map(i128::from);
        whole.or_else(|| number.as_u64().map(i128::from))
    };
    match (whole(a), whole(b)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a.as_f64() == b.as_f64(),
        (Some(whole), None) => is_float(whole, b),
        (None, Some(whole)) => is_float(whole, a),
    }
}

/// True when the float is exactly this whole number. A float writes each whole number without a fraction.
fn is_float(whole: i128, float: &Number) -> bool {
    let float = float.as_f64().filter(|float| float.abs() < 1e20);
    let text = float.map(|float| format!("{float:.0}"));
    float.is_some_and(|float| float.fract() == 0.0)
        && text.and_then(|text| text.parse().ok()) == Some(whole)
}
