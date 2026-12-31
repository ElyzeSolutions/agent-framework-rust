//! JSON that a file gets back as it was.

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::de::Error as _;
use serde_json::Value;

/// How many lists and maps can be inside each other. `serde_json` reads no more than this.
const DEEPEST: usize = 127;

/// The bytes of a value. A value that nobody could read again is an error now: later, everything in the file would be lost with it.
pub(crate) fn write(value: &Value) -> Result<Vec<u8>> {
    if is_deeper(value, DEEPEST) {
        let text = format!("A value has more than {DEEPEST} lists and maps inside each other.");
        return Err(Error::new(ErrorKind::Storage, text));
    }
    Ok(serde_json::to_vec(value)?)
}

fn is_deeper(value: &Value, left: usize) -> bool {
    let is_deeper = |part: &Value| left == 0 || is_deeper(part, left - 1);
    match value {
        Value::Array(list) => left == 0 || list.iter().any(is_deeper),
        Value::Object(map) => left == 0 || map.values().any(is_deeper),
        _ => false,
    }
}

/// The value of these bytes.
///
/// `serde_json` makes a float of a whole number with more than 64 bits. The next save would write another number, so it is an error.
pub(crate) fn read(bytes: &[u8]) -> serde_json::Result<Value> {
    let value = serde_json::from_slice(bytes)?;
    if has_large_integer(bytes) {
        return Err(serde_json::Error::custom(
            "a whole number has more than 64 bits",
        ));
    }
    Ok(value)
}

/// Looks for the number in good JSON.
fn has_large_integer(json: &[u8]) -> bool {
    let mut left = json;
    while let Some((first, rest)) = left.split_first() {
        left = match first {
            b'"' => after_text(rest),
            b'-' | b'0'..=b'9' => {
                let is_part =
                    |byte: &u8| matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E');
                let end = left.iter().position(|byte| !is_part(byte));
                let (number, rest) = left.split_at(end.unwrap_or(left.len()));
                if is_large_integer(number) {
                    return true;
                }
                rest
            }
            _ => rest,
        };
    }
    false
}

/// What comes after the end of a text.
fn after_text(mut json: &[u8]) -> &[u8] {
    loop {
        json = match json {
            [b'"', rest @ ..] => return rest,
            [b'\\', _, rest @ ..] | [_, rest @ ..] => rest,
            [] => return json,
        };
    }
}

fn is_large_integer(number: &[u8]) -> bool {
    let digits = number.strip_prefix(b"-").unwrap_or(number);
    if digits.len() < 19 || !digits.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let number = std::str::from_utf8(number).unwrap_or_default();
    number.parse::<u64>().is_err() && number.parse::<i64>().is_err()
}
