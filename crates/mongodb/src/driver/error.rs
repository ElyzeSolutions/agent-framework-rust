//! Why a server did not do what it was asked.

use std::error::Error as StdError;
use std::fmt;

use agent_framework_types::{Error, ErrorKind};
use mongodb::error::{Error as DriverError, ErrorKind as DriverKind, WriteFailure};

const BAD_LOGIN: [i32; 3] = [13, 18, 8000];
const OUT_OF_TIME: i32 = 50;
/// The server changes its role or goes away. The same command can work a moment later.
const PASSING: [i32; 13] = [
    6, 7, 89, 91, 134, 189, 262, 9001, 10_107, 11_600, 11_602, 13_435, 13_436,
];

/// The server did not do what it was asked.
///
/// The text has the code of the server, but not its words, because they can repeat values of a record or a password. The words are in
/// [`driver`](Self::driver). A program finds this error in the [`Error`] of an operation with [`Error::downcast_ref`].
#[derive(Clone)]
pub struct MongoError(Box<Inner>);

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    message: String,
    code: Option<i32>,
    driver: Option<DriverError>,
}

impl MongoError {
    /// The server gave an answer that nobody can use: `The answer of MongoDB has no key.`
    #[must_use]
    pub fn invalid(store: &str, what: &str) -> Self {
        Self::new(
            ErrorKind::IntegrationInvalidResponse,
            format!("The answer of {store} {what}."),
        )
    }

    fn new(kind: ErrorKind, message: String) -> Self {
        Self(Box::new(Inner {
            kind,
            message,
            code: None,
            driver: None,
        }))
    }

    /// The server refused an operation with this code.
    #[must_use]
    pub fn of_code(store: &str, code: i32, name: &str) -> Self {
        let kind = match code {
            code if BAD_LOGIN.contains(&code) => ErrorKind::IntegrationInvalidAuth,
            OUT_OF_TIME => ErrorKind::TimedOut,
            _ => ErrorKind::Integration,
        };
        // A name of a code is one word. Anything else does not come from the list of the server.
        let is_name = !name.is_empty() && name.bytes().all(|letter| letter.is_ascii_alphanumeric());
        let name = if is_name {
            format!(" ({name})")
        } else {
            String::new()
        };
        let mut error = Self::new(
            kind,
            format!("{store} refused the operation with the code {code}{name}."),
        );
        error.0.code = Some(code);
        error
    }

    /// An error of the driver.
    #[must_use]
    pub fn of_driver(store: &str, error: DriverError) -> Self {
        let new = |kind, what: &str| Self::new(kind, format!("{store} {what}."));
        let mut known = match &*error.kind {
            DriverKind::Command(error) => Self::of_code(store, error.code, &error.code_name),
            DriverKind::Write(WriteFailure::WriteError(error)) => {
                Self::of_code(store, error.code, error.code_name.as_deref().unwrap_or(""))
            }
            DriverKind::Write(WriteFailure::WriteConcernError(error)) => {
                Self::unconfirmed(store, error.code)
            }
            DriverKind::Authentication { .. } => {
                new(ErrorKind::IntegrationInvalidAuth, "refused the login")
            }
            DriverKind::ServerSelection { .. }
            | DriverKind::DnsResolve { .. }
            | DriverKind::Io(_)
            | DriverKind::ConnectionPoolCleared { .. } => {
                new(ErrorKind::Integration, "is not reachable")
            }
            DriverKind::InvalidArgument { .. } | DriverKind::InvalidTlsConfig { .. } => new(
                ErrorKind::InvalidValue,
                "cannot be used with these settings or options",
            ),
            DriverKind::InvalidResponse { .. } | DriverKind::Bson(_) => {
                Self::invalid(store, "is not in the form of the protocol")
            }
            _ => new(ErrorKind::Integration, "did not do the operation"),
        };
        known.0.driver = Some(error);
        known
    }

    /// The records are written, but not on as many servers as the program wants.
    pub(super) fn unconfirmed(store: &str, code: i32) -> Self {
        let text = format!(
            "{store} wrote the records, but it did not confirm the write concern (code {code})."
        );
        let mut error = Self::new(ErrorKind::Integration, text);
        error.0.code = Some(code);
        error
    }

    /// True when the same command can work a moment later.
    pub(super) fn is_passing(&self) -> bool {
        let is_broken = |error: &DriverError| {
            matches!(
                &*error.kind,
                DriverKind::Io(_) | DriverKind::ConnectionPoolCleared { .. }
            )
        };
        self.0.code.is_some_and(|code| PASSING.contains(&code))
            || self.0.driver.as_ref().is_some_and(is_broken)
    }

    /// The code of the server, for example 48 for a collection that is there already.
    #[must_use]
    pub fn code(&self) -> Option<i32> {
        self.0.code
    }

    /// The error of the driver, with the words of the server. They can hold data of your records.
    #[must_use]
    pub fn driver(&self) -> Option<&DriverError> {
        self.0.driver.as_ref()
    }
}

impl fmt::Display for MongoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

/// Without the words of the server.
impl fmt::Debug for MongoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MongoError")
            .field("message", &self.0.message)
            .finish_non_exhaustive()
    }
}

/// It has no source: a log that prints all sources would show the words of the server.
impl StdError for MongoError {}

impl From<MongoError> for Error {
    fn from(error: MongoError) -> Self {
        Self::new(error.0.kind, error.to_string()).with_source(error)
    }
}
