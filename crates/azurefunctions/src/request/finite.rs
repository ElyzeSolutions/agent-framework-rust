//! Numbers that have no form in JSON.

use serde::de::IgnoredAny;

/// True when a text would be JSON without `NaN`, `Infinity` and numbers that are too large. Python reads and writes these, so a caller
/// means JSON and no text.
pub(super) fn has_infinite_number(text: &str) -> bool {
    let mut clean = String::with_capacity(text.len());
    let mut is_changed = false;
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        let length = if next == '"' {
            length_of_string(rest)
        } else if is_of_word(next) {
            rest.find(|sign| !is_of_word(sign)).unwrap_or(rest.len())
        } else {
            next.len_utf8()
        };
        let (part, after) = rest.split_at(length);
        if is_infinite(part) {
            is_changed = true;
            clean.push('0');
        } else {
            clean.push_str(part);
        }
        rest = after;
    }
    is_changed && serde_json::from_str::<IgnoredAny>(&clean).is_ok()
}

/// The length with both quotes. A string without an end has all that is left.
fn length_of_string(text: &str) -> usize {
    let mut is_escaped = false;
    for (place, sign) in text.char_indices().skip(1) {
        match sign {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '"' => return place + 1,
            _ => {}
        }
    }
    text.len()
}

fn is_of_word(sign: char) -> bool {
    sign.is_ascii_alphanumeric() || matches!(sign, '+' | '-' | '.')
}

fn is_infinite(word: &str) -> bool {
    matches!(word, "NaN" | "Infinity" | "-Infinity")
        || (word.ends_with(|sign: char| sign.is_ascii_digit())
            && word.parse::<f64>().is_ok_and(f64::is_infinite))
}
