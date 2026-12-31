//! JSON as Python writes it: `", "` and `": "` between the parts.
//!
//! A model reads the text of a tool result, and a hash is taken from some texts. So the text must be the same in both languages.

use std::fmt::Write;

use serde_json::Value;

/// How [`spaced_json`] writes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Letters {
    /// Letters stay as they are.
    Unicode,
    /// All letters outside of ASCII are written as `\u00e9`.
    Ascii,
}

/// Writes a value as Python's `json.dumps` does. With `sorted`, the keys of all objects are in alphabetical order.
#[must_use]
pub fn spaced_json(value: &Value, letters: Letters, sorted: bool) -> String {
    let style = Style {
        letters,
        sorted,
        comma: ", ",
        colon: ": ",
    };
    let mut text = String::new();
    write_value(&mut text, value, style);
    text
}

/// The one text of a value, to compare it: sorted keys, no spaces, and only letters of ASCII. Python writes it with
/// `sort_keys=True, separators=(",", ":")`.
#[must_use]
pub fn canonical_json(value: &Value) -> String {
    let style = Style {
        letters: Letters::Ascii,
        sorted: true,
        comma: ",",
        colon: ":",
    };
    let mut text = String::new();
    write_value(&mut text, value, style);
    text
}

#[derive(Clone, Copy)]
struct Style {
    letters: Letters,
    sorted: bool,
    comma: &'static str,
    colon: &'static str,
}

fn write_value(text: &mut String, value: &Value, style: Style) {
    match value {
        Value::Array(items) => {
            text.push('[');
            for (position, item) in items.iter().enumerate() {
                if position > 0 {
                    text.push_str(style.comma);
                }
                write_value(text, item, style);
            }
            text.push(']');
        }
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            if style.sorted {
                fields.sort_by_key(|(key, _)| *key);
            }
            text.push('{');
            for (position, (key, value)) in fields.into_iter().enumerate() {
                if position > 0 {
                    text.push_str(style.comma);
                }
                write_text(text, key, style.letters);
                text.push_str(style.colon);
                write_value(text, value, style);
            }
            text.push('}');
        }
        Value::String(string) => write_text(text, string, style.letters),
        Value::Number(number) => match number.as_f64().filter(|_| number.is_f64()) {
            Some(float) => write_float(text, float, &number.to_string()),
            None => text.push_str(&number.to_string()),
        },
        Value::Null | Value::Bool(_) => text.push_str(&value.to_string()),
    }
}

/// Python writes `1e+16` and `1e-05`, where `serde_json` writes `1e16` and `0.00001`. The digits are the same. `Display` of Rust
/// chooses another last digit in rare cases, so it gives only the exponent here.
fn write_float(text: &mut String, float: f64, written: &str) {
    if float == 0.0 || (1e-4..1e16).contains(&float.abs()) {
        text.push_str(written);
        return;
    }
    let scientific = format!("{float:e}");
    let exponent = scientific.split_once('e').map_or("0", |(_, power)| power);
    let (sign, exponent) = exponent
        .strip_prefix('-')
        .map_or(('+', exponent), |exponent| ('-', exponent));
    let mantissa = written
        .split_once('e')
        .map_or(written, |(digits, _)| digits);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_matches('0');
    let (first, rest) = digits.split_at_checked(1).unwrap_or((digits, ""));
    let minus = if float < 0.0 { "-" } else { "" };
    let point = if rest.is_empty() { "" } else { "." };
    // Writing to a text never fails.
    let _ = write!(text, "{minus}{first}{point}{rest}e{sign}{exponent:0>2}");
}

fn write_text(text: &mut String, string: &str, letters: Letters) {
    // The escapes of serde_json for ASCII are the ones of Python. Only the delete character has none in serde_json.
    let is_plain = |letter: char| matches!(letter, ' '..='~');
    let quoted = Value::from(string).to_string();
    if letters == Letters::Unicode || quoted.chars().all(is_plain) {
        text.push_str(&quoted);
        return;
    }
    let mut units = [0; 2];
    for letter in quoted.chars() {
        if is_plain(letter) {
            text.push(letter);
        } else {
            for unit in letter.encode_utf16(&mut units) {
                // Writing to a text never fails.
                let _ = write!(text, "\\u{unit:04x}");
            }
        }
    }
}
