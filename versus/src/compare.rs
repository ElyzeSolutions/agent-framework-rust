//! The difference of two outcomes, short and readable.

use std::collections::BTreeSet;
use std::fmt::{Display, Formatter, Result};

use serde_json::Value;

/// The longest text of a value in a difference.
const LONGEST: usize = 160;

/// One place where two outcomes are different.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    /// The path in the JSON, for example `.turns[0].requests[1].body.input[2].call_id`.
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
/// The text and the type of an error are not compared, because they belong to a language. The kind is compared.
#[must_use]
pub fn differences(expected: &Value, actual: &Value) -> Vec<Difference> {
    let mut found = Vec::new();
    walk(String::new(), Some(expected), Some(actual), &mut found);
    found
}

fn walk(
    path: String,
    expected: Option<&Value>,
    actual: Option<&Value>,
    found: &mut Vec<Difference>,
) {
    match (expected, actual) {
        (Some(Value::Object(left)), Some(Value::Object(right))) => {
            let of_an_error = is_error_path(&path);
            for key in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
                if !(of_an_error && matches!(key.as_str(), "type" | "text")) {
                    walk(
                        format!("{path}.{key}"),
                        left.get(key),
                        right.get(key),
                        found,
                    );
                }
            }
        }
        (Some(Value::Array(left)), Some(Value::Array(right))) => {
            for index in 0..left.len().max(right.len()) {
                walk(
                    format!("{path}[{index}]"),
                    left.get(index),
                    right.get(index),
                    found,
                );
            }
        }
        (left, right) if left == right => {}
        (left, right) => found.push(Difference {
            path,
            expected: left.cloned(),
            actual: right.cloned(),
        }),
    }
}

/// The error of a turn, and not another field with the same name.
fn is_error_path(path: &str) -> bool {
    path.strip_prefix(".turns[")
        .and_then(|rest| rest.split_once(']'))
        .is_some_and(|(_, rest)| rest == ".error")
}
