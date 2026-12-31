//! Errors without values.

use std::fmt;

use agent_framework_sql::driver_error;
use agent_framework_types::{Error, ServiceFacts};

/// An error that the server gave.
///
/// The server puts the values of a record into some of its texts, for example the key that is there twice. This type has only what is safe
/// in a log. [`agent_framework_types::Error`] has it as its source.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerError {
    /// The code, for example `23505` for a key that is there already.
    pub code: String,
    /// The text of the server, when it cannot have a value in it.
    pub message: Option<String>,
    /// The name of the rule of the table that a record broke.
    pub constraint: Option<String>,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The server gave the code {}", self.code)?;
        if let Some(constraint) = &self.constraint {
            write!(f, " for the constraint '{constraint}'")?;
        }
        match &self.message {
            Some(message) => write!(f, ": {message}"),
            None => f.write_str("."),
        }
    }
}

impl std::error::Error for ServerError {}

/// The error for a caller.
pub(super) fn failed(error: tokio_postgres::Error) -> Error {
    let Some(server) = error.as_db_error() else {
        return driver_error("PostgreSQL", error);
    };
    let code = server.code().code();
    // Class 22 has wrong data and class 23 broken rules: their texts can quote the data.
    let is_safe = !code.starts_with("22") && !code.starts_with("23");
    driver_error(
        "PostgreSQL",
        ServerError {
            code: code.to_owned(),
            message: is_safe.then(|| server.message().to_owned()),
            constraint: server.constraint().map(str::to_owned),
        },
    )
    .with_detail(ServiceFacts::default().with_code(Some(code)))
}
