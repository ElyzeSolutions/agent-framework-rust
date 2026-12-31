//! Names in paths and headers.

use std::fmt::Write;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use crate::{CosmosError, CosmosErrorKind, PartitionKey};

const LONGEST_NAME: usize = 255;
const ENCODED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Writes a text so that it can be a part of a path.
pub(super) fn encoded(text: &str) -> String {
    utf8_percent_encode(text, ENCODED).to_string()
}

/// A name of a database or a container as a part of a path.
///
/// Nothing else of a caller ever comes into a path: ids of documents and values of partition keys go into bodies and headers. So no
/// id can point to another place.
pub(super) fn name(what: &str, name: &str) -> Result<String, CosmosError> {
    let is_possible = !name.trim().is_empty()
        && !matches!(name, "." | "..")
        && name.chars().count() <= LONGEST_NAME
        && !name.contains(['/', '\\', '?', '#']);
    if is_possible {
        return Ok(encoded(name));
    }
    let text = format!("The name of the {what} is not possible in Azure Cosmos DB.");
    Err(CosmosError::new(CosmosErrorKind::Invalid, text))
}

/// The partition key as the header wants it: a JSON list in ASCII.
pub(super) fn partition_header(key: &PartitionKey) -> String {
    let json = serde_json::Value::from(key.values()).to_string();
    let mut out = String::with_capacity(json.len());
    for letter in json.chars() {
        if matches!(letter, ' '..='~') {
            out.push(letter);
        } else {
            let mut units = [0; 2];
            for unit in letter.encode_utf16(&mut units) {
                // Writing to a text never fails.
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partition_key_is_ascii_and_keeps_its_borders() {
        for (values, expected) in [
            (vec!["s1"], r#"["s1"]"#),
            (vec!["a\",\"b", "c"], r#"["a\",\"b","c"]"#),
            (
                vec!["Zoë 🚀\n\u{7f}"],
                r#"["Zo\u00eb \ud83d\ude80\n\u007f"]"#,
            ),
        ] {
            assert_eq!(partition_header(&PartitionKey::levels(values)), expected);
        }
    }

    #[test]
    fn a_name_cannot_leave_its_place() {
        for wrong in ["", " ", ".", "..", "a/b", "a\\b", "a?b", "a#b"] {
            assert!(name("container", wrong).is_err(), "{wrong}");
        }
        assert!(name("container", &"x".repeat(256)).is_err());
        assert_eq!(name("container", "a b%2F").unwrap(), "a%20b%252F");
    }
}
