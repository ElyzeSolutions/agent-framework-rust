//! Splits a list of texts into requests that the service takes.

use crate::{MOST_BYTES, MOST_INPUTS};

/// The texts of each request, in their order. A text above the limit goes alone.
pub(crate) fn batches<'t>(mut texts: &'t [&'t str]) -> impl Iterator<Item = &'t [&'t str]> {
    std::iter::from_fn(move || {
        let mut size = 0;
        let fits = |text: &&&str| {
            size += cost(text);
            size <= MOST_BYTES
        };
        let count = texts.iter().take(MOST_INPUTS).take_while(fits).count();
        let (batch, rest) = texts.split_at_checked(count.max(1))?;
        texts = rest;
        Some(batch)
    })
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
