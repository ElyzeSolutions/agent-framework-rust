//! Splits a list of texts into requests that the service takes.

use agent_framework_core::types::{Content, Error, ErrorKind, Result};

use crate::{MOST_BYTES, MOST_INPUTS};

/// The texts of each request, in their order. A text above the limit goes alone.
///
/// The error for an input that is no text comes before the first request, because that one costs something.
pub(crate) fn batches(inputs: &[Content]) -> Result<Vec<&[Content]>> {
    let mut batches = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (index, input) in inputs.iter().enumerate() {
        let text = input.as_text().ok_or_else(|| no_text(input, index))?;
        let cost = cost(text);
        if index > start && (index - start == MOST_INPUTS || size + cost > MOST_BYTES) {
            batches.extend(inputs.get(start..index));
            (start, size) = (index, 0);
        }
        size += cost;
    }
    batches.extend(inputs.get(start..).filter(|rest| !rest.is_empty()));
    Ok(batches)
}

fn no_text(input: &Content, index: usize) -> Error {
    let kind = input.type_name();
    let text = format!("This API embeds only text, but the input at index {index} is '{kind}'.");
    Error::new(ErrorKind::InvalidValue, text)
}

/// The longest form of a text in JSON, with only ASCII letters, and its comma. So the limit does not depend on who writes the JSON.
fn cost(text: &str) -> usize {
    let escaped = |letter: char| match letter {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        ' '..='\u{7f}' => 1,
        letter => 6 * letter.len_utf16(),
    };
    text.chars().map(escaped).sum::<usize>() + 3
}
