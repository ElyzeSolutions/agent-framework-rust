//! The inputs of the tools, as the model sees them.

use serde_json::{Value, json};

use crate::tools::{hint, hint_or_null, list_with_hint, object};

pub(super) fn write() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Flat file name to write under; must not contain path separators."),
            "content": hint("string", "Full text content to write to the file."),
            "description": hint_or_null(
                "string",
                "Optional summary used to aid future discovery; recommended for large files.",
            ),
        }),
        &["file_name", "content"],
    )
}

pub(super) fn read() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name of the memory file to read."),
        }),
        &["file_name"],
    )
}

pub(super) fn delete() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name of the memory file to delete."),
        }),
        &["file_name"],
    )
}

pub(super) fn list() -> Value {
    object(
        &json!({
            "glob_pattern": hint_or_null(
                "string",
                "Optional glob (e.g. \"*.md\") matched against file names to filter the listing.",
            ),
        }),
        &[],
    )
}

pub(super) fn search() -> Value {
    object(
        &json!({
            "regex_pattern": hint("string", "Case-insensitive regex matched against file contents; 256 characters or fewer."),
            "glob_pattern": hint_or_null(
                "string",
                "Optional glob to filter which files are searched (e.g. \"*.md\", \"research*\").",
            ),
        }),
        &["regex_pattern"],
    )
}

pub(super) fn replace() -> Value {
    object(
        &json!({
            "file_name": hint("string", "Name of the memory file to modify."),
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
                "Optional: the text you believe is currently on that line, as reported by file_memory_grep. When \
                supplied, the edit is rejected unless it matches, which catches an out-of-date line number or a \
                file that changed since you looked. The trailing newline is ignored in the comparison.",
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
            "file_name": hint("string", "Name of the memory file to modify."),
            "edits": edits,
        }),
        &["file_name", "edits"],
    )
}
