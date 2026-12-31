//! What a log line says about an error.
//!
//! The text of an error can repeat what a person, a model, a tool or a service wrote. So a line has it only when the program allows
//! private data. `parity check` finds a line that does not ask.

use std::error::Error as StdError;
use std::fmt;
use std::io;

use agent_framework_transport::{ServiceError, TransportError};
use agent_framework_types::{Error, ServiceFacts};
use http::StatusCode;

use super::Telemetry;

/// What a log line says about an error: its kind, and the status, the code and the request id of a service. The text of the error follows
/// only when the process may tell private data.
///
/// ```
/// use agent_framework_core::telemetry::log_text;
/// # use agent_framework_core::types::{Error, ErrorKind};
/// # let error = Error::new(ErrorKind::Storage, "the note of a person");
///
/// tracing::warn!(error = %log_text(&error), "the session was not saved");
/// ```
///
/// A run can have its own switches. Where they are at hand, use [`Telemetry::log_text`].
pub fn log_text<E: StdError + 'static>(error: &E) -> LogText<'_> {
    Telemetry::process().log_text(error)
}

/// A text that can be private, for a log line: the text itself when the process may tell private data, else `<hidden>`.
///
/// For an error use [`log_text`]. Where the switches of a run are at hand, use [`Telemetry::log_private`].
pub fn log_private<T: fmt::Display + ?Sized>(text: &T) -> LogPrivate<'_, T> {
    Telemetry::process().log_private(text)
}

impl Telemetry {
    /// What a log line says about an error, see [`log_text`].
    pub fn log_text<'a, E: StdError + 'static>(&self, error: &'a E) -> LogText<'a> {
        LogText {
            error,
            name: std::any::type_name::<E>(),
            is_shown: self.is_sensitive(),
        }
    }

    /// A text that can be private, for a log line, see [`log_private`].
    pub fn log_private<'a, T: fmt::Display + ?Sized>(&self, text: &'a T) -> LogPrivate<'a, T> {
        LogPrivate {
            text,
            is_shown: self.is_sensitive(),
        }
    }
}

/// An error for a log line. [`log_text`] makes it.
#[derive(Clone, Copy)]
pub struct LogText<'a> {
    error: &'a (dyn StdError + 'static),
    name: &'static str,
    is_shown: bool,
}

impl LogText<'_> {
    /// Says with an own setting of the program if the text follows. The switches do not count then.
    #[must_use]
    pub const fn shown_when(mut self, is_shown: bool) -> Self {
        self.is_shown = is_shown;
        self
    }
}

/// A text for a log line. [`log_private`] makes it.
#[derive(Clone, Copy)]
pub struct LogPrivate<'a, T: ?Sized> {
    text: &'a T,
    is_shown: bool,
}

impl<T: ?Sized> LogPrivate<'_, T> {
    /// Says with an own setting of the program if the text follows. The switches do not count then.
    #[must_use]
    pub const fn shown_when(mut self, is_shown: bool) -> Self {
        self.is_shown = is_shown;
        self
    }
}

impl fmt::Display for LogText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let own = kind_of(self.error);
        f.write_str(own.as_deref().unwrap_or_else(|| short(self.name)))?;
        let cause = causes(self.error).skip(1).find_map(kind_of);
        if let Some(cause) = cause.filter(|cause| own.as_ref() != Some(cause)) {
            write!(f, " caused by {cause}")?;
        }
        let mut facts = causes(self.error).filter_map(facts_of);
        if let Some(facts) = facts.find(|facts| *facts != ServiceFacts::default()) {
            write!(f, " ({facts})")?;
        }
        if self.is_shown {
            write!(f, ": {}", self.error)?;
        }
        Ok(())
    }
}

/// The same as the text, so `?` in a log line is no way around the rule.
impl fmt::Debug for LogText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl<T: fmt::Display + ?Sized> fmt::Display for LogPrivate<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_shown {
            self.text.fmt(f)
        } else {
            f.write_str("<hidden>")
        }
    }
}

impl<T: fmt::Display + ?Sized> fmt::Debug for LogPrivate<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The error and its causes. An error that is its own cause must not hold the log for ever.
fn causes<'a>(
    error: &'a (dyn StdError + 'static),
) -> impl Iterator<Item = &'a (dyn StdError + 'static)> {
    std::iter::successors(Some(error), |error| (*error).source()).take(16)
}

/// The kind of an error that this crate knows.
fn kind_of(error: &(dyn StdError + 'static)) -> Option<String> {
    if let Some(error) = error.downcast_ref::<Error>() {
        return Some(super::error_name(error));
    }
    if let Some(error) = error.downcast_ref::<io::Error>() {
        return Some(format!("{:?}", error.kind()));
    }
    if let Some(error) = error.downcast_ref::<TransportError>() {
        return Some(format!("{:?}", error.kind()));
    }
    // Its text can have a piece of the JSON, its place cannot.
    let error = error.downcast_ref::<serde_json::Error>()?;
    let (line, column) = (error.line(), error.column());
    Some(format!(
        "{:?} error in JSON at {line}:{column}",
        error.classify()
    ))
}

/// The safe facts about the answer of a service. An error of a client has them as its cause or as a detail.
fn facts_of(error: &(dyn StdError + 'static)) -> Option<ServiceFacts> {
    if let Some(error) = error.downcast_ref::<ServiceError>() {
        let facts = ServiceFacts::new(error.status.map(|status| status.as_u16()));
        let facts = facts.with_code(error.code.as_deref());
        return Some(facts.with_request_id(error.request_id()));
    }
    let error = error.downcast_ref::<Error>()?;
    let status = || error.detail::<StatusCode>().map(StatusCode::as_u16);
    let given = error.detail::<ServiceFacts>().cloned();
    given.or_else(|| status().map(ServiceFacts::new))
}

/// `ShellError` of `agent_framework_tools::shell::error::ShellError`.
fn short(name: &'static str) -> &'static str {
    let path = name.split('<').next().unwrap_or(name);
    path.rsplit("::").next().unwrap_or(path)
}
