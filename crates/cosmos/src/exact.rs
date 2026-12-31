//! Numbers that the service would change.
//!
//! The service keeps each number with 53 bits, and it writes `1.0` as `1`. So a document has the exact text of such numbers in a field
//! of its own. A reader that does not know the field finds everything else where it always was.

use std::fmt::Write as _;

use agent_framework_core::types::JsonMap;
use serde_json::{Number, Value};

/// The field of a document. A key in it is a JSON pointer, and its value is the number as a text.
pub(crate) const FIELD: &str = "exact_numbers";
/// The lists and objects that can be inside of each other. The reader takes 127, and an answer of the service has two around the
/// document.
pub(crate) const DEEPEST: usize = 125;
/// The largest whole number up to which the service keeps each one.
const LARGEST_WHOLE: u64 = 1 << 53;

/// Notes each number that the service would change. `None` when the value has more than [`DEEPEST`] lists and objects.
pub(crate) fn note(value: &Value) -> Option<JsonMap> {
    let mut exact = JsonMap::new();
    collect(value, 1, &mut String::new(), &mut exact).then_some(exact)
}

fn collect(value: &Value, depth: usize, path: &mut String, exact: &mut JsonMap) -> bool {
    let length = path.len();
    let is_fine = match value {
        Value::Number(number) => {
            if !is_kept(number) {
                exact.insert(path.clone(), number.to_string().into());
            }
            true
        }
        Value::Array(_) | Value::Object(_) if depth > DEEPEST => false,
        Value::Array(list) => list.iter().enumerate().all(|(index, value)| {
            path.truncate(length);
            // Writing to a text never fails.
            let _ = write!(path, "/{index}");
            collect(value, depth + 1, path, exact)
        }),
        Value::Object(map) => map.iter().all(|(key, value)| {
            path.truncate(length);
            path.push('/');
            path.push_str(&key.replace('~', "~0").replace('/', "~1"));
            collect(value, depth + 1, path, exact)
        }),
        _ => true,
    };
    path.truncate(length);
    is_fine
}

fn is_kept(number: &Number) -> bool {
    match (number.as_i64(), number.as_f64()) {
        (Some(whole), _) => whole.unsigned_abs() <= LARGEST_WHOLE,
        // A whole number above the range of `i64`.
        (None, _) if number.is_u64() => false,
        (None, number) => number.is_some_and(|number| number.fract().abs() > 0.0),
    }
}

/// Puts the exact numbers into a value that comes from the service. It only changes numbers.
pub(crate) fn bring_back(value: &mut Value, exact: &Value) {
    for (path, text) in exact.as_object().into_iter().flatten() {
        let number = text.as_str().map(serde_json::from_str::<Number>);
        if let (Some(place @ Value::Number(_)), Some(Ok(number))) =
            (value.pointer_mut(path), number)
        {
            *place = number.into();
        }
    }
}
