//! Errors without values.

use std::fmt;

use agent_framework_sql::driver_error;
use agent_framework_types::Error;

/// The kinds of errors whose texts have names and limits, but never a value of a record or an address.
const SAFE: [&str; 6] = [
    "Binder Error",
    "Catalog Error",
    "Dependency Error",
    "Not implemented Error",
    "Out of Memory Error",
    "Parser Error",
];

/// An error that `DuckDB` gave.
///
/// The database puts the values of a record into some of its texts, for example the key that is there twice. This type has only what is
/// safe in a log. [`agent_framework_types::Error`] has it as its source.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DatabaseError {
    /// The kind, for example `Constraint Error` for a key that is there already.
    pub kind: String,
    /// The text of the database, when it cannot have a value in it.
    pub message: Option<String>,
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The database gave a '{}'", self.kind)?;
        match &self.message {
            Some(message) => write!(f, ": {message}"),
            None => f.write_str("."),
        }
    }
}

impl std::error::Error for DatabaseError {}

impl DatabaseError {
    /// The text of the database starts with the kind.
    fn new(text: &str) -> Self {
        let (kind, message) = text.split_once(':').unwrap_or((text, ""));
        let is_kind = kind.ends_with(" Error") && kind.len() <= 40;
        Self {
            kind: if is_kind { kind } else { "Error" }.to_owned(),
            message: SAFE.contains(&kind).then(|| message.trim().to_owned()),
        }
    }
}

/// The error for a caller.
pub(super) fn failed(error: duckdb::Error) -> Error {
    match error {
        duckdb::Error::DuckDBFailure(_, text) => {
            driver_error("DuckDB", DatabaseError::new(&text.unwrap_or_default()))
        }
        // The other ones are about the call of the driver. Some of them quote a value or a statement.
        _ => driver_error("DuckDB", "The driver could not run the statement."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_with_a_value_stays_here() {
        let error = DatabaseError::new("Constraint Error: Duplicate key \"id: secret\" violates");
        assert_eq!(error.kind, "Constraint Error");
        assert!(!error.to_string().contains("secret"), "{error}");
        let error = DatabaseError::new("the value secret is wrong");
        assert!(!format!("{error} {error:?}").contains("secret"));
        let error = DatabaseError::new("Catalog Error: Table with name notes does not exist!");
        assert!(error.to_string().contains("notes"), "{error}");
    }
}
