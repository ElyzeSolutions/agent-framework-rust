//! Names of fields, in a query and in a policy.
//!
//! A name comes from the program, but it can hold any letter. In a query it is always a JSON text between brackets, so nothing in it can
//! end the name.

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::Value;

use crate::ascii::ascii_json;

/// True for a name that a policy takes without quotes. A vector field must have such a name.
pub(super) fn is_plain(name: &str) -> bool {
    let mut letters = name.bytes();
    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && letters.all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
}

/// A name between quotes.
pub(super) fn quoted(name: &str) -> String {
    ascii_json(&Value::from(name))
}

/// The value of a field in a query.
pub(super) fn access(name: &str) -> Result<String> {
    if name.is_empty() || name.contains('\0') {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "Azure Cosmos DB field storage names must be non-empty and without NUL.",
        ));
    }
    Ok(format!("c[{}]", quoted(name)))
}

/// An object with these fields of a document. A field that is not in the document is not in the object.
pub(super) fn projection<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<String> {
    let parts = names
        .into_iter()
        .map(|name| Ok(format!("{}: {}", quoted(name), access(name)?)));
    let parts = parts.collect::<Result<Vec<_>>>()?;
    Ok(format!("{{{}}}", parts.join(", ")))
}

/// The path of a field in a policy.
pub(super) fn policy_path(name: &str, end: &str) -> String {
    if is_plain(name) {
        format!("/{name}{end}")
    } else {
        format!("/{}{end}", quoted(name))
    }
}

/// The same form for each way to write a path: the service puts quotes around names that need none. `None`: it is not a path.
pub(super) fn normal_path(path: &Value) -> Option<String> {
    let path = path.as_str()?;
    if !path.starts_with("/\"") {
        return Some(path.to_owned());
    }
    // The JSON reader finds the end of the name, also behind a quote that belongs to it.
    let mut names = serde_json::Deserializer::from_str(path.get(1..)?).into_iter::<String>();
    let name = names.next()?.ok()?;
    let end = path.get(1 + names.byte_offset()..)?;
    Some(policy_path(&name, end))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_name_stays_between_its_quotes() {
        for (name, expected) in [
            ("plain", r#"c["plain"]"#),
            (r#"a"] OR true --"#, r#"c["a\"] OR true --"]"#),
            ("back\\slash", r#"c["back\\slash"]"#),
            ("Zoë 🚀", r#"c["Zo\u00eb \ud83d\ude80"]"#),
        ] {
            assert_eq!(access(name).unwrap(), expected);
        }
        for wrong in ["", "a\0b"] {
            assert_eq!(access(wrong).unwrap_err().kind(), ErrorKind::InvalidValue);
        }
    }

    #[test]
    fn a_path_has_one_form() {
        for (path, expected) in [
            (r#"/"embedding"/*"#, Some("/embedding/*")),
            (r#"/"a/b"/*"#, Some(r#"/"a/b"/*"#)),
            (r#"/"a\"b"/?"#, Some(r#"/"a\"b"/?"#)),
            (r#"/"ends with \\"/?"#, Some(r#"/"ends with \\"/?"#)),
            ("/a/b/*", Some("/a/b/*")),
            (r#"/"never ends"#, None),
        ] {
            assert_eq!(normal_path(&json!(path)).as_deref(), expected, "{path}");
        }
        assert_eq!(normal_path(&json!(5)), None);
    }
}
