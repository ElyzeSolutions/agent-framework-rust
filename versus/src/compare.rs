//! The difference of two outcomes, short and readable.

use std::collections::BTreeSet;
use std::fmt::{Display, Formatter, Result};

use serde_json::{Map, Value};

/// The longest text of a value in a difference.
const LONGEST: usize = 160;

/// Fields with JSON that a person or the model wrote. The model reads it as text, so the order of the keys counts in it.
pub(crate) const ORDERED_FIELDS: [&str; 3] = ["arguments", "parameters", "schema"];

/// One place where two outcomes are different.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    /// The path in the JSON, for example `.turns[0].requests[1].body.input[2].call_id`. It ends with `.keys()` when only
    /// the order of the keys is different.
    pub path: String,
    /// The value in the first outcome.
    pub expected: Option<Value>,
    /// The value in the second outcome.
    pub actual: Option<Value>,
}

impl Display for Difference {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> Result {
        let show =
            |value: &Option<Value>| value.as_ref().map_or_else(|| "nothing".to_owned(), short);
        write!(
            formatter,
            "{}: expected {}, got {}",
            self.path,
            show(&self.expected),
            show(&self.actual)
        )
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() <= LONGEST {
        return text;
    }
    let start: String = text.chars().take(LONGEST).collect();
    format!("{start}... ({} characters)", text.chars().count())
}

/// Finds all differences of two normalized outcomes.
///
/// The text and the type of an error are not compared, because they belong to a language. The kind is compared. The order
/// of keys is only compared in `arguments`, `parameters` and `schema`.
#[must_use]
pub fn differences(expected: &Value, actual: &Value) -> Vec<Difference> {
    let mut found = Vec::new();
    let start = Place {
        path: String::new(),
        ordered: false,
    };
    walk(start, Some(expected), Some(actual), &mut found);
    found
}

/// Where the comparison is.
struct Place {
    path: String,
    /// The order of the keys counts here.
    ordered: bool,
}

impl Place {
    fn field(&self, key: &str) -> Self {
        Self {
            path: format!("{}.{key}", self.path),
            ordered: self.ordered || ORDERED_FIELDS.contains(&key),
        }
    }

    fn entry(&self, index: usize) -> Self {
        Self {
            path: format!("{}[{index}]", self.path),
            ordered: self.ordered,
        }
    }
}

fn walk(
    place: Place,
    expected: Option<&Value>,
    actual: Option<&Value>,
    found: &mut Vec<Difference>,
) {
    match (expected, actual) {
        (Some(Value::Object(left)), Some(Value::Object(right))) => {
            if place.ordered {
                compare_order(&place, left, right, found);
            }
            let of_an_error = is_error_path(&place.path);
            for key in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
                if !(of_an_error && matches!(key.as_str(), "type" | "text")) {
                    walk(place.field(key), left.get(key), right.get(key), found);
                }
            }
        }
        (Some(Value::Array(left)), Some(Value::Array(right))) => {
            for index in 0..left.len().max(right.len()) {
                walk(place.entry(index), left.get(index), right.get(index), found);
            }
        }
        (left, right) if left == right => {}
        (left, right) => found.push(Difference {
            path: place.path,
            expected: left.cloned(),
            actual: right.cloned(),
        }),
    }
}

/// A key that only one side has is another difference, so only the shared keys count.
fn compare_order(
    place: &Place,
    left: &Map<String, Value>,
    right: &Map<String, Value>,
    found: &mut Vec<Difference>,
) {
    let shared = |one: &Map<String, Value>, other: &Map<String, Value>| {
        let keys = one.keys().filter(|key| other.contains_key(*key));
        Value::from_iter(keys.cloned())
    };
    let (expected, actual) = (shared(left, right), shared(right, left));
    if expected != actual {
        found.push(Difference {
            path: format!("{}.keys()", place.path),
            expected: Some(expected),
            actual: Some(actual),
        });
    }
}

/// The error of a turn, and not another field with the same name.
fn is_error_path(path: &str) -> bool {
    path.strip_prefix(".turns[")
        .and_then(|rest| rest.split_once(']'))
        .is_some_and(|(_, rest)| rest == ".error")
}
