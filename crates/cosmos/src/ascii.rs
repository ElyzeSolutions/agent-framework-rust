//! JSON in ASCII, for the places that take nothing else.

use std::fmt::Write;

use serde_json::Value;

/// The JSON text of a value, with each letter that is not ASCII as an escape.
pub(crate) fn ascii_json(value: &Value) -> String {
    let json = value.to_string();
    let mut out = String::with_capacity(json.len());
    for letter in json.chars() {
        if matches!(letter, ' '..='~') {
            out.push(letter);
        } else {
            let mut units = [0; 2];
            for unit in letter.encode_utf16(&mut units) {
                // Writing to a text never fails.
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}
