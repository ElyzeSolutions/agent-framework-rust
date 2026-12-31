//! Compares two JSON texts by their values.

use std::collections::BTreeMap;

use serde_json::Value;
use serde_json::value::RawValue;

/// The order of the fields, the spaces and the form of a number do not matter. A text that is not JSON must be the same.
pub(super) fn is_same_json(one: &str, other: &str) -> bool {
    // A `Value` also has a limit for the depth, so `is_same` ends.
    let is_json = |text| serde_json::from_str::<Value>(text).is_ok();
    one == other || is_json(one) && is_json(other) && is_same(one, other)
}

fn read<'a, T: serde::Deserialize<'a>>(one: &'a str, other: &'a str) -> Option<(T, T)> {
    let read = |text: &'a str| serde_json::from_str(text).ok();
    read(one).zip(read(other))
}

fn is_same(one: &str, other: &str) -> bool {
    let (one, other) = (one.trim(), other.trim());
    let kind = |text: &str| match text.bytes().next() {
        Some(b'-' | b'0'..=b'9') => b'0',
        first => first.unwrap_or_default(),
    };
    if kind(one) != kind(other) {
        return false;
    }
    match kind(one) {
        b'{' => read::<BTreeMap<String, &RawValue>>(one, other).is_some_and(|(one, other)| {
            one.len() == other.len()
                && one.iter().all(|(key, value)| {
                    let other = other.get(key);
                    other.is_some_and(|other| is_same(value.get(), other.get()))
                })
        }),
        b'[' => read::<Vec<&RawValue>>(one, other).is_some_and(|(one, other)| {
            let mut pairs = one.iter().zip(&other);
            one.len() == other.len() && pairs.all(|(one, other)| is_same(one.get(), other.get()))
        }),
        b'"' => read::<String>(one, other).is_some_and(|(one, other)| one == other),
        // A float has not enough digits: two different numbers can have the same one.
        b'0' => is_whole(one) == is_whole(other) && decimal(one) == decimal(other),
        _ => one == other,
    }
}

/// A tool can tell 1 from 1.0, so they are not the same.
fn is_whole(text: &str) -> bool {
    !text.contains(['.', 'e', 'E'])
}

/// The digits and the exponent of a number: 1.50 and 15e-1 give the same.
fn decimal(text: &str) -> (bool, String, i64) {
    let (is_negative, text) = match text.strip_prefix('-') {
        Some(text) => (true, text),
        None => (false, text),
    };
    let (digits, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let exponent: i64 = exponent.parse().unwrap_or_default();
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let digits = format!("{whole}{part}");
    let digits = digits.trim_start_matches('0');
    let short = digits.trim_end_matches('0');
    if short.is_empty() {
        return (false, String::new(), 0);
    }
    let length = |text: &str| i64::try_from(text.len()).unwrap_or(i64::MAX);
    let zeros = length(digits) - length(short);
    let exponent = exponent.saturating_sub(length(part)).saturating_add(zeros);
    (is_negative, short.to_owned(), exponent)
}

#[cfg(test)]
mod tests {
    use super::is_same_json;

    #[test]
    fn values_count_and_not_their_form() {
        let same = [
            ("1.0", "1e0"),
            ("150.0", "1.5E2"),
            ("-0", "0"),
            (
                "{\"a\": 1, \"b\": [true, null]}",
                "{\"b\":[true,null],\"a\":1}",
            ),
            ("\"\\u4e2d\"", "\"\u{4e2d}\""),
            ("opaque", "opaque"),
        ];
        for (one, other) in same {
            assert!(is_same_json(one, other), "{one} {other}");
        }
        let different = [
            ("1.00000000000000000001", "1.00000000000000000002"),
            ("1", "1.0"),
            ("1", "true"),
            ("1", "\"1\""),
            ("1", "-1"),
            ("10", "1"),
            ("[1]", "[1,1]"),
            ("{\"a\":1}", "{\"b\":1}"),
            ("opaque", "different"),
        ];
        for (one, other) in different {
            assert!(!is_same_json(one, other), "{one} {other}");
        }
    }

    #[test]
    fn a_very_deep_text_is_only_compared_as_text() {
        let deep = "[".repeat(100_000);
        assert!(is_same_json(&deep, &deep));
        assert!(!is_same_json(&deep, &format!("{deep} ")));
    }
}
