//! The inputs of the tools, as the model sees them.

use serde_json::{Value, json};

use crate::tools::{hint, hint_or_null, list_with_hint, object};

pub(super) fn read() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name (relative path) of the file to read."),
        }),
        &["file_name"],
    )
}

pub(super) fn read_lines() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name (relative path) of the file to read."),
            "start_line": hint("integer", "1-based line number to read from, inclusive."),
            "end_line": hint_or_null(
                "integer",
                "1-based line number to read to, inclusive. Omit to read to the end of the file; a value past \
                the last line is clamped to it.",
            ),
        }),
        &["file_name", "start_line"],
    )
}

pub(super) fn list() -> Value {
    object(
        &json!({
            "directory": hint_or_null("string", "Relative directory to list; omit or pass empty to list the root."),
            "glob_pattern": hint_or_null(
                "string",
                "Optional glob (e.g. \"*.md\") matched against entry names to filter the listing.",
            ),
        }),
        &[],
    )
}

pub(super) fn search() -> Value {
    object(
        &json!({
            "regex_pattern": hint("string", "Case-insensitive regex matched against file contents; 256 characters or fewer."),
            "directory": hint_or_null("string", "Optional relative directory to search; omit or pass empty for the root."),
            "glob_pattern": hint_or_null(
                "string",
                "Optional glob to filter which files are searched (e.g. \"*.md\", \"reports/*\").",
            ),
        }),
        &["regex_pattern"],
    )
}

pub(super) fn write() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name (relative path) of the file to write."),
            "content": hint("string", "Full text content to write to the file."),
            "overwrite": hint("boolean", "When true, replace an existing file; otherwise writing fails if it exists."),
        }),
        &["file_name", "content"],
    )
}

pub(super) fn delete() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name (relative path) of the file to delete."),
        }),
        &["file_name"],
    )
}

pub(super) fn replace() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name (relative path) of the file to modify."),
            "old_string": hint("string", "Substring to find and replace."),
            "new_string": hint("string", "Replacement text."),
            "replace_all": hint(
                "boolean",
                "When true, replace every occurrence; when false, fail unless exactly one occurrence exists.",
            ),
        }),
        &["file_name", "old_string", "new_string"],
    )
}

pub(super) fn replace_lines() -> Value {
    let line = object(
        &json!({
            "line_number": hint("integer", "1-based line number to replace."),
            "new_line": hint(
                "string",
                "Literal replacement text for the line, including any trailing newline you want to keep (the \
                editor does not add one). Set to an empty string to delete the line entirely, including its line \
                break.",
            ),
            "expected_line": hint_or_null(
                "string",
                "Optional: the text you believe is currently on that line, as reported by `file_access_grep`, \
                which may have the same configured prefix as the enclosing tool. Give the line's own text only: \
                `file_access_read_lines`, with the same optional prefix, prefixes each line with its number and \
                a tab, and that prefix is not part of the line. When supplied, the edit is rejected unless it \
                matches, which catches an out-of-date line number or a file that changed since you looked. The \
                trailing newline is ignored in the comparison.",
            ),
        }),
        &["line_number", "new_line"],
    );
    let edits = list_with_hint(
        &line,
        "List of 1-based line numbers and their literal replacement text.",
    );
    object(
        &json!({
            "file_name": hint("string", "Name (relative path) of the file to modify."),
            "edits": edits,
        }),
        &["file_name", "edits"],
    )
}
