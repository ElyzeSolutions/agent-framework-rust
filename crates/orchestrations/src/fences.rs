//! Code blocks in the text of a model.

const FENCE: &str = "```";

/// The texts inside of the Markdown code blocks, in their order. Many models put JSON into one.
///
/// A block begins with three or more backticks and can name its language. It ends at the next backticks that are as many and end their
/// line, so backticks inside of a JSON text do not end it. A block without an end does not count. The time grows only with the length
/// of the text.
#[must_use]
pub fn fence_bodies(text: &str) -> Vec<&str> {
    let mut bodies = Vec::new();
    let mut rest = text;
    while let Some((_, opened)) = rest.split_once(FENCE) {
        let after = opened.trim_start_matches('`');
        let marker = "`".repeat(FENCE.len() + opened.len() - after.len());
        let Some((body, next)) = until_close(without_language(after), &marker) else {
            break;
        };
        let body = body.trim();
        if !body.is_empty() {
            bodies.push(body);
        }
        rest = next;
    }
    bodies
}

/// Drops a name such as `json` or `application/json`. It begins with a letter, so JSON on the same line stays.
fn without_language(text: &str) -> &str {
    let name = text.trim_start_matches([' ', '\t']);
    if name.starts_with(char::is_alphabetic) {
        let belongs = |letter: char| letter.is_alphanumeric() || "_-+./".contains(letter);
        name.trim_start_matches(belongs)
    } else {
        text
    }
}

/// The text before the closing backticks, and the text after them.
fn until_close<'a>(text: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    let mut from = 0;
    loop {
        let start = from + text.get(from..)?.find(marker)?;
        let after = text.get(start..)?.trim_start_matches('`');
        let line = after.trim_start_matches([' ', '\t', '\r']);
        if line.is_empty() || line.starts_with('\n') {
            return Some((text.get(..start)?, after));
        }
        from = text.len() - line.len();
    }
}
