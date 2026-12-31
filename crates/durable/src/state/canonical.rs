//! JSON with one way to write each value, for a digest that is the same in Python.

use std::fmt::Write as _;

use agent_framework_core::types::JsonMap;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// The SHA-256 of a JSON object: no spaces, the keys in order, and each letter as it is. Python gets the same one.
///
/// A program that exports a state names the state by this digest, see [`Migration`](super::Migration).
#[must_use]
pub fn snapshot_digest(json: &JsonMap) -> String {
    let mut text = String::new();
    write_object(&mut text, json);
    text_digest(&text)
}

/// The SHA-256 of a text, as small hexadecimal digits.
pub(crate) fn text_digest(text: &str) -> String {
    hex(&Sha256::digest(text))
}

fn write_object(text: &mut String, map: &JsonMap) {
    let mut fields: Vec<_> = map.iter().collect();
    fields.sort_by_key(|(key, _)| *key);
    text.push('{');
    for (number, (key, value)) in fields.into_iter().enumerate() {
        if number > 0 {
            text.push(',');
        }
        // Writing into a text cannot fail.
        let _ = write!(text, "{}:", Value::from(key.as_str()));
        write_value(text, value);
    }
    text.push('}');
}

fn write_value(text: &mut String, value: &Value) {
    match value {
        Value::Object(map) => write_object(text, map),
        Value::Array(items) => {
            text.push('[');
            for (number, item) in items.iter().enumerate() {
                if number > 0 {
                    text.push(',');
                }
                write_value(text, item);
            }
            text.push(']');
        }
        Value::Number(number) if number.is_f64() => {
            write_float(text, number.as_f64().unwrap_or_default());
        }
        other => {
            let _ = write!(text, "{other}");
        }
    }
}

/// Python writes `1e+16` and `1e-05` where Rust writes `1e16` and `1e-5`. The digits are the same.
fn write_float(text: &mut String, number: f64) {
    let short = format!("{number:e}");
    let (digits, exponent) = short.split_once('e').unwrap_or((&short, "0"));
    let exponent: i32 = exponent.parse().unwrap_or_default();
    let _ = if (-4..16).contains(&exponent) {
        write!(text, "{number:?}")
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        write!(text, "{digits}e{sign}{:02}", exponent.unsigned_abs())
    };
}

/// Writes bytes as small hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// Whether a value is a digest as [`snapshot_digest`] writes it.
pub(crate) fn is_digest(value: &Value) -> bool {
    let is_hex = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let text = value.as_str();
    text.is_some_and(|text| text.len() == 64 && text.bytes().all(is_hex))
}
