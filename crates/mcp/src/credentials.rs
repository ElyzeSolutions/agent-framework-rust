//! The headers of the person who asks.

use std::fmt;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Values};
use http::HeaderMap;

use crate::Refusal;

/// Gives the headers for the requests of one person.
///
/// It is asked before each call, with the values of the run. So the token lives in the values of the program, and never in a
/// session, in the arguments of a tool or in a log. Return a cached token while it is valid.
pub trait Credentials: Send + Sync {
    /// The headers for this person. An error stops the call.
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>>;

    /// Asked when the server refused the headers of a request, for example because the token ended or needs more rights. With new headers
    /// the request goes out one more time. `None`: there are no better ones, and the call ends with the error of the server.
    ///
    /// The new headers must have the same [person](CallHeaders::of) and [scope](CallHeaders::within) as before. Without one of the two nobody
    /// is asked here: persons without an id share a connection, and one must not get the token of another. Keep the new token, so that
    /// [`headers`](Self::headers) gives it from now on.
    ///
    /// Several requests of one person can fail at the same time. They wait for one answer. The time limits of the requests stand meanwhile,
    /// so a person can sign in again. When all calls of the person ended, the future is dropped. An error is in the log only with its kind.
    fn headers_after<'a>(
        &'a self,
        _values: &'a Values,
        _refusal: &'a Refusal,
    ) -> BoxFuture<'a, Result<Option<CallHeaders>>> {
        Box::pin(std::future::ready(Ok(None)))
    }
}

/// The headers of one person. `Debug` shows only their names.
#[derive(Clone, Default)]
pub struct CallHeaders {
    /// A stable id of the person, for example the object id. With it a new token keeps the connection and the list of tools.
    ///
    /// Without it the headers are the identity: a new token opens a new connection.
    pub principal: Option<String>,
    /// Separates the connections of one person, for example the id of a request that the server ties to its connection.
    pub scope: Option<String>,
    /// The headers.
    pub headers: HeaderMap,
}

impl CallHeaders {
    /// Headers without an id of the person.
    #[must_use]
    pub const fn new(headers: HeaderMap) -> Self {
        Self {
            principal: None,
            scope: None,
            headers,
        }
    }

    /// Says whose headers these are.
    #[must_use]
    pub fn of(mut self, principal: impl Into<String>) -> Self {
        self.principal = Some(principal.into());
        self
    }

    /// Gives this part of the work of the person a connection of its own. With a scope, new headers keep the connection.
    #[must_use]
    pub fn within(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }
}

impl fmt::Debug for CallHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallHeaders")
            .field("has_principal", &self.principal.is_some())
            .field("has_scope", &self.scope.is_some())
            .field("headers", &self.headers.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Whose connection it is. It has no `Debug`: it can hold a token.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Identity {
    /// A server without credentials.
    Shared,
    Person {
        principal: Option<String>,
        scope: Option<String>,
    },
    /// Names in small letters and values, sorted.
    Headers(Vec<(String, Vec<u8>)>),
}

impl Identity {
    /// True when the program says whose connection it is.
    pub(crate) const fn is_named(&self) -> bool {
        matches!(self, Self::Person { .. })
    }

    pub(crate) fn of(call: &CallHeaders) -> Self {
        if call.principal.is_some() || call.scope.is_some() {
            return Self::Person {
                principal: call.principal.clone(),
                scope: call.scope.clone(),
            };
        }
        let entries = call.headers.iter();
        let mut entries: Vec<_> = entries
            .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            .collect();
        entries.sort();
        if entries.is_empty() {
            Self::Shared
        } else {
            Self::Headers(entries)
        }
    }
}
