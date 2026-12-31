//! Repairs the JSON of Python.
//!
//! `json.dumps` writes `NaN` and `Infinity`, and halves of letters that are no letter alone. JSON has neither, so one such value would cost
//! the whole result.

const REPLACEMENT: &str = "\\ufffd";

/// The same JSON with these values as texts, and with letters instead of their numbers. Numbers keep all their digits.
pub(super) fn repair(json: &str) -> String {
    let mut repaired = String::with_capacity(json.len());
    let mut rest = json;
    while let Some(quote) = rest.find('"') {
        let (before, string) = rest.split_at(quote);
        push_values(before, &mut repaired);
        let (string, after) = string.split_at(end_of_string(string));
        push_string(string, &mut repaired);
        rest = after;
    }
    push_values(rest, &mut repaired);
    repaired
}

/// What stands between two strings.
fn push_values(json: &str, repaired: &mut String) {
    if !json.contains(['N', 'I']) {
        repaired.push_str(json);
        return;
    }
    let json = json.replace("NaN", "\"NaN\"");
    let json = json.replace("Infinity", "\"Infinity\"");
    repaired.push_str(&json.replace("-\"Infinity\"", "\"-Infinity\""));
}

/// The length of the string at the start, with both quotation marks.
fn end_of_string(json: &str) -> usize {
    let mut is_escaped = true;
    for (at, byte) in json.bytes().enumerate() {
        match byte {
            _ if is_escaped => is_escaped = false,
            b'\\' => is_escaped = true,
            b'"' => return at + 1,
            _ => {}
        }
    }
    json.len()
}

fn push_string(string: &str, repaired: &mut String) {
    if !string.contains('\\') {
        repaired.push_str(string);
        return;
    }
    let read = |string: &str| {
        let text: String = serde_json::from_str(string).ok()?;
        serde_json::to_string(&text).ok()
    };
    let text = read(string).or_else(|| read(&without_halves(string)));
    repaired.push_str(text.as_deref().unwrap_or(string));
}

/// Without halves of letters that stand alone.
fn without_halves(string: &str) -> String {
    let mut whole = String::with_capacity(string.len());
    let mut rest = string;
    while let Some(at) = rest.find('\\') {
        let (before, escape) = rest.split_at(at);
        whole.push_str(before);
        let next = || escape.get(6..).and_then(number);
        let (length, is_whole) = match number(escape) {
            Some(0xD800..0xDC00) if matches!(next(), Some(0xDC00..0xE000)) => (12, true),
            Some(0xD800..0xE000) => (6, false),
            Some(_) => (6, true),
            None => (2, true),
        };
        let (escape, after) = escape.split_at_checked(length).unwrap_or((escape, ""));
        whole.push_str(if is_whole { escape } else { REPLACEMENT });
        rest = after;
    }
    whole.push_str(rest);
    whole
}

/// The number of an escape such as `\u00e9` at the start.
fn number(escape: &str) -> Option<u16> {
    let digits = escape.strip_prefix("\\u")?.get(..4)?;
    u16::from_str_radix(digits, 16).ok()
}
