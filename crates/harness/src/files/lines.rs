//! Lines of a text, and changes to them.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::error::{FileError, FileResult};

/// The lines of a text. All line numbers count these parts, starting with 1.
///
/// Only `\n` ends a line, and it stays on its line. So a text that ends with `\n` has an empty last line, and an empty text has one
/// empty line. All lines together are the text again.
///
/// ```
/// use agent_framework_harness::files::split_lines;
///
/// assert_eq!(split_lines("one\r\ntwo\n").collect::<Vec<_>>(), ["one\r\n", "two\n", ""]);
/// ```
pub fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    // `split_inclusive` gives no empty line at the end.
    let last = (text.is_empty() || text.ends_with('\n')).then_some("");
    text.split_inclusive('\n').chain(last)
}

/// A line without its `\n` or `\r\n`. A lonely `\r` is a letter of the line.
pub(super) fn without_end(line: &str) -> &str {
    let without = line.strip_suffix("\r\n");
    without.unwrap_or_else(|| line.strip_suffix('\n').unwrap_or(line))
}

/// The lines from `start` to `end`, both included. Without `end`, or with one after the last line, it goes to the end of the text.
///
/// # Errors
///
/// A number is not positive, `end` is before `start`, or there is no line `start`.
pub fn line_range(text: &str, start: i64, end: Option<i64>) -> Result<Vec<&str>, FileError> {
    let positive = |name: &str, number: i64| match usize::try_from(number) {
        Ok(number) if number > 0 => Ok(number),
        _ => Err(FileError::Refused(format!(
            "{name} must be a positive integer, got {number}."
        ))),
    };
    let first = positive("start_line", start)?;
    let last = end.map(|end| positive("end_line", end)).transpose()?;
    if last.is_some_and(|last| last < first) {
        let end = last.unwrap_or_default();
        return Err(FileError::Refused(format!(
            "end_line ({end}) must not be less than start_line ({start})."
        )));
    }
    let count = last.map_or(usize::MAX, |last| last - first + 1);
    let lines: Vec<_> = split_lines(text).skip(first - 1).take(count).collect();
    if lines.is_empty() {
        let total = split_lines(text).count();
        return Err(FileError::Refused(format!(
            "start_line {start} is out of range (file has {total} lines)."
        )));
    }
    Ok(lines)
}

/// Replaces a part of a text. The answer is the new text and the number of changes.
pub(crate) fn replace_text(
    text: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> FileResult<(String, usize)> {
    if old.is_empty() {
        return Err(FileError::refused("old_string must not be empty."));
    }
    match text.matches(old).count() {
        0 => Err(FileError::Refused(format!(
            "old_string not found: '{old}'."
        ))),
        count if count > 1 && !replace_all => Err(FileError::Refused(format!(
            "old_string occurs {count} times; pass replace_all=true to replace all, or provide a more specific old_string."
        ))),
        count => Ok((text.replace(old, new), count)),
    }
}

/// The new text of one line.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct LineEdit {
    line_number: i64,
    /// The text with its own line end. An empty text removes the line.
    new_line: String,
    /// The text that the model expects there now.
    #[serde(default)]
    expected_line: Option<String>,
}

/// Replaces whole lines. When one edit is wrong, nothing changes.
pub(crate) fn replace_lines(text: &str, edits: &[LineEdit]) -> FileResult<String> {
    if edits.is_empty() {
        return Err(FileError::refused(
            "At least one line edit must be provided.",
        ));
    }
    let mut lines: Vec<&str> = split_lines(text).collect();
    let total = lines.len();
    let mut known = BTreeSet::new();
    for edit in edits {
        let number = edit.line_number;
        if !known.insert(number) {
            return Err(FileError::Refused(format!(
                "Duplicate line_number {number} in edits."
            )));
        }
        let place = usize::try_from(number).ok().and_then(|n| n.checked_sub(1));
        // Each line changes at most one time, so the expected text is compared with the old text.
        let Some(line) = place.and_then(|place| lines.get_mut(place)) else {
            return Err(FileError::Refused(format!(
                "line_number {number} is out of range (file has {total} lines)."
            )));
        };
        if let Some(expected) = &edit.expected_line
            && without_end(expected) != without_end(line)
        {
            return Err(FileError::Refused(format!(
                "line_number {number} does not match the expected text. Re-read the file to get current line numbers."
            )));
        }
        *line = &edit.new_line;
    }
    Ok(lines.concat())
}
