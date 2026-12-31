//! What can go wrong between this crate and the server.

use std::error::Error as StdError;

use agent_framework_types::{Error, ErrorKind, Result};
use redis::{ErrorKind as RedisKind, RedisError};

/// A command has no good answer.
pub(crate) enum Failure {
    /// The driver or the server says why.
    Redis(RedisError),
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

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        let error = match failure {
            Failure::Redis(error) => error,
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
            (RedisKind::AuthenticationFailed, _) | (_, Some("NOAUTH" | "NOPERM" | "WRONGPASS")) => {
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
