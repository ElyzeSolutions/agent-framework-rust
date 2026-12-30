//! Writes JSON so that a person can read it: a value that fits into one line stays in one line.

use serde_json::Value;

/// The width of a line.
const WIDTH: usize = 120;

/// The text of a value, with a line break at the end.
pub(crate) fn readable(value: &Value) -> String {
    let mut text = String::new();
    write(value, 0, 0, &mut text);
    text.push('\n');
    text
}

/// `used` is the number of characters that the line already has.
fn write(value: &Value, depth: usize, used: usize, text: &mut String) {
    let line = value.to_string();
    if used + line.chars().count() < WIDTH {
        text.push_str(&line);
        return;
    }
    match value {
        Value::Array(entries) => {
            let entries = entries.iter().map(|entry| (String::new(), entry));
            write_lines(['[', ']'], entries, depth, text);
        }
        Value::Object(object) => {
            let entries = object
                .iter()
                .map(|(key, entry)| (format!("{}: ", Value::from(key.as_str())), entry));
            write_lines(['{', '}'], entries, depth, text);
        }
        _ => text.push_str(&line),
    }
}

fn write_lines<'a>(
    [open, close]: [char; 2],
    entries: impl Iterator<Item = (String, &'a Value)>,
    depth: usize,
    text: &mut String,
) {
    text.push(open);
    let indent = "  ".repeat(depth + 1);
    for (index, (key, entry)) in entries.enumerate() {
        text.push_str(if index == 0 { "\n" } else { ",\n" });
        text.push_str(&indent);
        text.push_str(&key);
        write(entry, depth + 1, indent.len() + key.len(), text);
    }
    text.push('\n');
    text.push_str(&"  ".repeat(depth));
    text.push(close);
}
