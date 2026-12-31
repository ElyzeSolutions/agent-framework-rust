//! The signs before a list item.

/// The longest number of an item, as in `CommonMark`.
const DIGITS: usize = 9;

/// The sign before an item.
pub(super) struct Marker {
    /// Its length. All its characters are ASCII.
    pub(super) length: usize,
    /// Nothing comes after it in this line.
    pub(super) empty: bool,
    /// It can start a list directly after the text of a paragraph. A number can do this only when it is 1, so a
    /// sentence with a year at the start of a line stays in one piece.
    pub(super) interrupts: bool,
}

impl Marker {
    /// Reads `-`, `*`, `+`, `1.` or `1)` with a space or the end of the line after it.
    pub(super) fn read(text: &str) -> Option<Self> {
        let rest = text.trim_start_matches(|char: char| char.is_ascii_digit());
        let digits = text.len() - rest.len();
        let signs: &[char] = if digits == 0 {
            &['-', '*', '+']
        } else {
            &['.', ')']
        };
        let after = rest.strip_prefix(signs)?;
        if digits > DIGITS || !(after.is_empty() || after.starts_with([' ', '\t'])) {
            return None;
        }
        let empty = super::line::is_blank(after);
        let one = text
            .get(..digits)
            .is_some_and(|number| number.parse() == Ok(1_u32));
        Some(Self {
            length: digits + 1,
            empty,
            interrupts: !empty && (digits == 0 || one),
        })
    }
}
