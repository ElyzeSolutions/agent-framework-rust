//! What can go wrong between this program and an MCP server.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, ServiceFacts};
use serde_json::Value;

/// The code of JSON-RPC for a method that the server does not know.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// Why a request to an MCP server failed.
///
/// Each error of this crate has it as its source, so a program finds it with [`Error::downcast_ref`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum McpError {
    /// The connection ended before the request went out. The server did not see it, so it is safe to send it again.
    #[error("the connection to the MCP server is closed")]
    Closed,
    /// The connection ended while the request was open. The server can have done the work.
    #[error("the connection to the MCP server was lost during the request")]
    Lost,
    /// The server answered with an error.
    #[error("{message}")]
    Rpc {
        /// The code of JSON-RPC.
        code: i64,
        /// The text of the server.
        message: String,
        /// More data of the server.
        data: Option<Value>,
    },
    /// The server did not answer in time.
    #[error("the MCP server did not answer within {} seconds", .0.as_secs_f64())]
    TimedOut(Duration),
    /// A long call did not end in [`TaskOptions::max_time`](crate::TaskOptions::max_time). The server got a request to cancel it.
    #[error("the long call did not end within {} seconds and was cancelled", .0.as_secs_f64())]
    TaskTimedOut(Duration),
    /// The pages of a list did not all arrive in [`discovery_timeout`](crate::McpServerBuilder::discovery_timeout). The old list stays.
    #[error("the lists of the MCP server did not load within {} seconds", .0.as_secs_f64())]
    DiscoveryTimedOut(Duration),
    /// The server does not accept the credentials. The person must sign in again.
    #[error("the MCP server needs a new sign-in")]
    SignInNeeded {
        /// The header `WWW-Authenticate` of the server.
        challenge: Option<String>,
    },
    /// The server knows the person, but the person may not do this.
    #[error("the MCP server does not allow this")]
    Forbidden {
        /// The header `WWW-Authenticate` of the server.
        challenge: Option<String>,
    },
    /// Another HTTP error.
    #[error("the MCP server answered with HTTP status {status}")]
    Http {
        /// The status.
        status: u16,
        /// The header `Retry-After` of the server.
        retry_after: Option<String>,
    },
    /// The answer is larger than the limit. It was not read to its end.
    #[error("the answer of the MCP server is larger than {limit} bytes")]
    TooLarge {
        /// The limit in bytes.
        limit: usize,
    },
    /// The process of the server did not start. Its source is the [`io::Error`] of the system, so a program can see if the server is missing
    /// or if it may not run.
    #[error(transparent)]
    NotStarted(StartError),
    /// Another error.
    #[error("{0}")]
    Other(String),
}

/// Why the process of a server did not start.
///
/// Two of them are equal when they have the same kind and text.
#[derive(Debug, Clone)]
pub struct StartError(Arc<io::Error>);

impl From<io::Error> for StartError {
    fn from(cause: io::Error) -> Self {
        Self(Arc::new(cause))
    }
}

impl PartialEq for StartError {
    fn eq(&self, other: &Self) -> bool {
        self.0.kind() == other.0.kind() && self.0.to_string() == other.0.to_string()
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the program did not start: {}", self.0)
    }
}

impl StdError for StartError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&*self.0)
    }
}

impl McpError {
    /// An error of the server with a code of JSON-RPC.
    #[must_use]
    pub fn rpc(code: i64, message: impl Into<String>) -> Self {
        Self::Rpc {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// True when a new connection can help.
    #[must_use]
    pub const fn is_connection_loss(&self) -> bool {
        matches!(self, Self::Closed | Self::Lost)
    }

    /// The same error for a later request of one piece of work. The server saw the first request, so a second try is not safe.
    pub(crate) fn after_start(self) -> Self {
        match self {
            Self::Closed => Self::Lost,
            other => other,
        }
    }

    /// True when the server does not know the method.
    #[must_use]
    pub const fn is_unknown_method(&self) -> bool {
        matches!(self, Self::Rpc { code, .. } if *code == METHOD_NOT_FOUND)
    }

    /// A short, stable name for traces. It never has a text of the server.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Closed => "connection_closed",
            Self::Lost => "connection_lost",
            Self::Rpc { .. } => "rpc_error",
            Self::TimedOut(_) => "timeout",
            Self::TaskTimedOut(_) => "task_timeout",
            Self::DiscoveryTimedOut(_) => "discovery_timeout",
            Self::SignInNeeded { .. } => "sign_in_needed",
            Self::Forbidden { .. } => "forbidden",
            Self::Http { .. } => "http_error",
            Self::TooLarge { .. } => "response_too_large",
            Self::NotStarted(_) => "not_started",
            Self::Other(_) => "other",
        }
    }

    /// The error of the framework, with this one as its source.
    pub(crate) fn into_error(self, kind: ErrorKind, message: impl Into<String>) -> Error {
        let (status, code) = match &self {
            Self::Http { status, .. } => (Some(*status), None),
            Self::Rpc { code, .. } => (None, Some(code.to_string())),
            _ => (None, None),
        };
        let facts =
            ServiceFacts::new(status).with_code(Some(code.as_deref().unwrap_or(self.name())));
        Error::new(kind, message)
            .with_detail(facts)
            .with_source(self)
    }
}

/// An error in the settings of the program.
pub(crate) fn wrong_setting(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
