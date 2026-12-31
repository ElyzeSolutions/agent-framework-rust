//! Names of the server: identifiers and types.

use std::borrow::Cow;

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::{Field, FieldType};

/// Compares the code units of a text, so that upper case, accents and widths are different.
pub(super) const COLLATION: &str = "Latin1_General_100_BIN2";

/// Quotes a name. The server counts UTF-16 units.
pub(super) fn quote(name: &str) -> Result<String> {
    if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > 128 {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "SQL Server identifiers must contain 1-128 UTF-16 code units and no NUL.",
        ));
    }
    Ok(format!("[{}]", name.replace(']', "]]")))
}

/// The type of a column that has no vector.
pub(super) fn column_type(field: &Field, ty: &FieldType) -> Option<Cow<'static, str>> {
    Some(match ty {
        FieldType::Text => {
            // An index takes no longer text.
            let width = if field.is_key() || field.is_indexed() {
                "450"
            } else {
                "MAX"
            };
            format!("NVARCHAR({width}) COLLATE {COLLATION}").into()
        }
        FieldType::Integer => "BIGINT".into(),
        FieldType::Float => "FLOAT(53)".into(),
        FieldType::Bool => "BIT".into(),
        FieldType::Uuid => "UNIQUEIDENTIFIER".into(),
        FieldType::Bytes => "VARBINARY(MAX)".into(),
        FieldType::Date => "DATE".into(),
        FieldType::DateTime => "DATETIME2(7)".into(),
        FieldType::List(_) | FieldType::Json => "NVARCHAR(MAX)".into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_a_limit_in_code_units() {
        for name in [
            "",
            "no\0identifier",
            &"a".repeat(129),
            &"\u{1f680}".repeat(65),
        ] {
            assert_eq!(quote(name).unwrap_err().kind(), ErrorKind::InvalidValue);
        }
        assert!(quote(&"\u{1f680}".repeat(64)).is_ok());
        assert_eq!(quote("a]b").unwrap(), "[a]]b]");
    }
}
