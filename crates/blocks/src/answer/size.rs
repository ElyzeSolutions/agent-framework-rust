//! The length of a text in JSON.

/// The fixed part of one operation or block in JSON: keys, numbers and signs.
pub(super) const FRAME: usize = 200;

/// The number of UTF-16 units that a character needs in a JSON string.
fn unit(char: char) -> usize {
    match char {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => char.len_utf16(),
    }
}

/// The number of UTF-16 units that a text needs in JSON.
pub(super) fn json(text: &str) -> usize {
    text.chars().map(unit).sum()
}

/// The first part of a text that needs at most `room` units in JSON: its length in bytes, and its units.
pub(super) fn fits(text: &str, room: usize) -> (usize, usize) {
    let mut used = 0;
    for (at, char) in text.char_indices() {
        let next = used + unit(char);
        if next > room {
            return (at, used);
        }
        used = next;
    }
    (text.len(), used)
}
