//! Writes facts as YAML.

use serde_json::Number;

use crate::result::Plain;

const LINE: &str = "---";
/// A text that starts with one of these letters has another meaning in YAML.
const SPECIAL_STARTS: &str = "-?:,[]{}#&*!|>'\"%@`";
const WORDS: [&str; 8] = ["true", "false", "yes", "no", "on", "off", "null", "~"];

/// The facts between two lines of `---`.
pub(super) fn front_matter(facts: &[(String, Plain)]) -> String {
    let mut out = LINE.to_owned();
    mapping(&mut out, facts, 0);
    out.push('\n');
    out.push_str(LINE);
    out
}

/// The text after the facts at its start. A text without facts comes back whole.
pub(super) fn after_front_matter(text: &str) -> &str {
    let mut lines = text.split_inclusive('\n');
    let is_line = |line: &str| line.trim_end_matches(['\r', '\n']) == LINE;
    if !lines.next().is_some_and(is_line) {
        return text;
    }
    // Without a second line, `---` was only a rule in the text.
    if lines.any(is_line) {
        text.get(text.len() - lines.map(str::len).sum::<usize>()..)
            .unwrap_or_default()
    } else {
        text
    }
}

fn new_line(out: &mut String, indent: usize) {
    out.push('\n');
    out.push_str(&"  ".repeat(indent));
}

fn mapping(out: &mut String, entries: &[(String, Plain)], indent: usize) {
    for (name, value) in entries {
        new_line(out, indent);
        entry(out, name, value, indent, indent);
    }
}

fn sequence(out: &mut String, items: &[Plain], indent: usize) {
    for item in items {
        new_line(out, indent);
        out.push_str("- ");
        let Plain::Map(entries) = item else {
            out.push_str(&scalar(item, indent + 1));
            continue;
        };
        if entries.is_empty() {
            out.push_str("{}");
        }
        for (index, (name, value)) in entries.iter().enumerate() {
            if index > 0 {
                new_line(out, indent + 1);
            }
            // The library of the service writes a list below its own item two steps further.
            entry(out, name, value, indent + 1, indent + 2);
        }
    }
}

/// Writes a name and its value. The line has its indent already.
fn entry(out: &mut String, name: &str, value: &Plain, indent: usize, list_indent: usize) {
    out.push_str(&quoted(name, indent + 1));
    out.push(':');
    match value {
        Plain::Map(entries) if !entries.is_empty() => mapping(out, entries, indent + 1),
        Plain::List(items) if !items.is_empty() => sequence(out, items, list_indent),
        value => {
            out.push(' ');
            out.push_str(&scalar(value, indent + 1));
        }
    }
}

fn scalar(value: &Plain, indent: usize) -> String {
    match value {
        Plain::Null => "null".to_owned(),
        Plain::Bool(value) => value.to_string(),
        Plain::Number(value) => number(value),
        Plain::Text(value) => quoted(value, indent),
        // A list inside of a list. JSON is YAML too.
        Plain::List(items) => {
            let items: Vec<_> = items.iter().map(|item| scalar(item, indent)).collect();
            format!("[{}]", items.join(", "))
        }
        Plain::Map(entries) => {
            let entries = entries.iter().map(|(name, value)| {
                format!("{}: {}", quoted(name, indent), scalar(value, indent))
            });
            format!("{{{}}}", entries.collect::<Vec<_>>().join(", "))
        }
    }
}

/// `610.0` is `610`.
fn number(value: &Number) -> String {
    match value.as_f64().filter(|_| value.is_f64()) {
        Some(value) => (value + 0.0).to_string(),
        None => value.to_string(),
    }
}

/// Later lines get an indent, so a line of `---` in a value does not end the facts.
fn quoted(text: &str, indent: usize) -> String {
    if !needs_quotes(text) {
        return text.to_owned();
    }
    let text = text.replace('\'', "''");
    let text = text.replace('\n', &format!("\n{}", "  ".repeat(indent)));
    format!("'{text}'")
}

fn needs_quotes(text: &str) -> bool {
    text.trim() != text
        || text.is_empty()
        || text.starts_with(|letter| SPECIAL_STARTS.contains(letter))
        || text.ends_with(':')
        || [": ", "# ", " #", "\n", "\r"]
            .iter()
            .any(|mark| text.contains(mark))
        || WORDS.iter().any(|word| word.eq_ignore_ascii_case(text))
        || text.parse::<f64>().is_ok()
        || starts_with_date(text)
}

fn starts_with_date(text: &str) -> bool {
    let form = b"0000-00-00";
    let fits = |(letter, form): (&u8, &u8)| match form {
        b'0' => letter.is_ascii_digit(),
        form => letter == form,
    };
    text.len() >= form.len() && text.as_bytes().iter().zip(form).all(fits)
}
