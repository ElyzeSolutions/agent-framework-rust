//! Finds a JSON object in the text of a model.

use agent_framework_core::types::{JsonMap, Result};

use crate::fences::fence_bodies;
use crate::invalid;

/// Reads the first code block with an object, or the first object in the text. Some models write it as Python does: with `True`, `None`
/// and texts in single quotes.
pub(super) fn read_object(text: &str) -> Result<JsonMap> {
    let is_object = |body: &&str| body.starts_with('{') && body.ends_with('}');
    let block = fence_bodies(text).into_iter().find(is_object);
    let object = match block {
        Some(block) => block,
        None => first_object(text)?,
    };
    let as_json = serde_json::from_str(object).ok();
    let as_python = || serde_json::from_str(&from_python(object)?).ok();
    as_json
        .or_else(as_python)
        .ok_or_else(|| invalid("Unable to parse JSON from model output."))
}

/// The text from the first opening brace to its closing one. Braces inside of texts do not count.
fn first_object(text: &str) -> Result<&str> {
    let start = text.find('{');
    let text = start.and_then(|start| text.get(start..));
    let text = text.ok_or_else(|| invalid("No JSON object found."))?;
    let (mut depth, mut in_text, mut escaped) = (0_usize, false, false);
    for (place, letter) in text.char_indices() {
        if in_text {
            in_text = escaped || letter != '"';
            escaped = !escaped && letter == '\\';
            continue;
        }
        match letter {
            '"' => in_text = true,
            '{' => depth += 1,
            '}' if depth == 1 => return text.get(..=place).ok_or_else(unbalanced),
            '}' => depth -= 1,
            _ => {}
        }
    }
    Err(unbalanced())
}

fn unbalanced() -> agent_framework_core::types::Error {
    invalid("Unbalanced JSON braces.")
}

/// Writes a Python value as JSON.
fn from_python(text: &str) -> Option<String> {
    let mut json = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        let after = rest.get(letter.len_utf8()..)?;
        rest = match letter {
            '\'' | '"' => copy_text(after, letter, &mut json)?,
            '}' | ']' => {
                // Python allows a comma after the last value.
                let end = json.trim_end();
                let end = end.strip_suffix(',').unwrap_or(end).len();
                json.truncate(end);
                json.push(letter);
                after
            }
            _ if letter.is_alphabetic() => {
                let end = rest.find(|letter: char| !letter.is_alphanumeric());
                let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
                json.push_str(match word {
                    "True" | "true" => "true",
                    "False" | "false" => "false",
                    "None" | "null" => "null",
                    _ => return None,
                });
                after
            }
            _ => {
                json.push(letter);
                after
            }
        };
    }
    Some(json)
}

/// Copies a text up to its closing quote, and gives what comes after it.
fn copy_text<'a>(text: &'a str, quote: char, json: &mut String) -> Option<&'a str> {
    json.push('"');
    let mut escaped = false;
    for (place, letter) in text.char_indices() {
        if escaped {
            escaped = false;
            if letter != '\'' {
                json.push('\\');
            }
            json.push(letter);
        } else if letter == quote {
            json.push('"');
            return text.get(place + letter.len_utf8()..);
        } else if letter == '\\' {
            escaped = true;
        } else {
            if letter == '"' {
                json.push('\\');
            }
            json.push(letter);
        }
    }
    None
}
