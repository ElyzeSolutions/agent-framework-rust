//! What can go wrong between this crate and the server.

use std::error::Error as StdError;

use agent_framework_types::{Error, ErrorKind, Result};
use redis::{ErrorKind as RedisKind, RedisError};

/// A command has no good answer.
pub(crate) enum Failure {
    /// The driver or the server says why.
    Redis(RedisError),
    /// The connection broke after a change was sent, and the change is not sent again.
    Unclear(RedisError),
    /// There is no token for the login.
    Token(Box<dyn StdError + Send + Sync>),
}

impl From<RedisError> for Failure {
    fn from(error: RedisError) -> Self {
        Self::Redis(error)
    }
}

impl Failure {
    /// The connection does not work any more. Nobody knows if the server saw the command.
    pub(crate) fn is_broken(&self) -> bool {
        matches!(self, Self::Redis(error) if is_broken(error))
    }

    /// The answer did not come in time.
    pub(crate) fn is_timeout(&self) -> bool {
        matches!(self, Self::Redis(error) if error.is_timeout())
    }

    /// The answer came, but it is not in the form of the protocol.
    #[cfg(feature = "vectors")]
    pub(crate) fn is_unreadable(&self) -> bool {
        matches!(self, Self::Redis(error) if error.kind() == RedisKind::Parse)
    }
}

pub(crate) fn is_broken(error: &RedisError) -> bool {
    error.is_connection_dropped() || error.is_unrecoverable_error()
}

/// The error of a connection that did not open, without the words of the server: some servers repeat a command that they do not know, and
/// this one has the password.
pub(crate) fn not_opened(error: RedisError) -> Failure {
    if error.is_io_error() {
        return error.into();
    }
    let code = error.code().filter(|code| is_code(code));
    let kind = if code.is_some_and(is_login) {
        RedisKind::AuthenticationFailed
    } else {
        error.kind()
    };
    let text = "The server did not open the connection";
    let clean: RedisError = match code {
        Some(code) => (kind, text, code.to_owned()).into(),
        None => (kind, text).into(),
    };
    clean.into()
}

/// The login is wrong, or a right is missing.
fn is_login(code: &str) -> bool {
    matches!(code, "NOAUTH" | "NOPERM" | "WRONGPASS")
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        let error = match failure {
            Failure::Redis(error) => error,
            Failure::Unclear(error) => {
                let text = "The connection to Redis broke, and it is not known if the server did the command.";
                return Self::new(ErrorKind::Integration, text).with_source(error);
            }
            Failure::Token(error) => {
                let text = "There is no access token for Redis.";
                return Self::new(ErrorKind::IntegrationInvalidAuth, text).with_source(error);
            }
        };
        // The words of the server can have a part of the command in them, so only the code is in the text.
        let code = error.code().filter(|code| is_code(code));
        let (kind, text) = match (error.kind(), code) {
            _ if error.is_timeout() => {
                let text = "Redis did not answer in time.".to_owned();
                (ErrorKind::TimedOut, text)
            }
            (kind, code)
                if kind == RedisKind::AuthenticationFailed || code.is_some_and(is_login) =>
            {
                let text = "Redis refused the login, or a right is missing.".to_owned();
                (ErrorKind::IntegrationInvalidAuth, text)
            }
            (RedisKind::Parse | RedisKind::UnexpectedReturnType, _) => (
                ErrorKind::IntegrationInvalidResponse,
                "Redis gave an answer that this crate cannot read.".to_owned(),
            ),
            (_, Some(code)) => {
                let text = format!("Redis refused the command with the code {code}.");
                (ErrorKind::Integration, text)
            }
            _ => {
                let text = format!("The command for Redis failed: {}.", error.category());
                (ErrorKind::Integration, text)
            }
        };
        Self::new(kind, text).with_source(error)
    }
}

/// Some servers begin an error with a word and not with a code.
fn is_code(word: &str) -> bool {
    let is_part = |letter: char| letter.is_ascii_uppercase() || letter == '_';
    !word.is_empty() && word.chars().all(is_part)
}

pub(crate) fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}
