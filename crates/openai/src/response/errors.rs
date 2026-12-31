//! What went wrong with a request or an answer, as typed values.
//!
//! Each error of the framework here has one of these values. A caller finds it with
//! [`Error::downcast_ref`](agent_framework_core::types::Error::downcast_ref) or
//! [`Error::detail`](agent_framework_core::types::Error::detail).

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::TransportError;
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use super::json::{Fields, is_said};

/// The service refused a request or stopped an answer. It is the cause of the error of the framework.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ServiceError {
    /// The status of the answer. `None` when the error came inside of an answer.
    pub status: Option<StatusCode>,
    /// The code, for example `context_length_exceeded`.
    pub code: Option<String>,
    /// The text of the service.
    pub message: Option<String>,
    /// The field of the request that the error is about.
    pub param: Option<String>,
    /// The headers of the answer.
    pub headers: HeaderMap,
    /// The error as the service sent it.
    pub body: Value,
}

impl ServiceError {
    /// The id of the request in the logs of the service.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        request_id(&self.headers)
    }

    /// How long the service wants the caller to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        let number = |name| header(&self.headers, name)?.parse::<f64>().ok();
        let seconds = number("retry-after-ms").map(|ms| ms / 1000.0);
        Duration::try_from_secs_f64(seconds.or_else(|| number("retry-after"))?).ok()
    }

    /// Reads an event or a body with an error. The details are in the field `error`, or beside it.
    pub(crate) fn read(body: &Value) -> Self {
        let Some(error) = body.field("error").filter(|error| is_said(error)) else {
            return Self::of(body);
        };
        let (inner, outer) = (Self::of(error), Self::of(body));
        Self {
            code: inner.code.or(outer.code),
            message: inner.message.or(outer.message),
            param: inner.param.or(outer.param),
            ..inner
        }
    }

    /// Reads the error object of the service.
    pub(crate) fn of(error: &Value) -> Self {
        let code = error.field("code").map(|code| match code {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        });
        // Services with FastAPI say what is wrong in `detail`.
        let message = error.filled("message").or_else(|| error.filled("detail"));
        let message = message.map(str::to_owned);
        let message = message.or_else(|| error.as_str().map(shortened));
        Self {
            code: code.filter(|code| !code.is_empty()),
            message: message.filter(|text| !text.is_empty()),
            param: error.name("param"),
            body: error.clone(),
            ..Self::default()
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "HTTP {}", status.as_u16())?,
            None => f.write_str("OpenAI streaming error")?,
        }
        if let Some(code) = &self.code {
            write!(f, ": {code}")?;
        }
        if let Some(message) = &self.message {
            write!(f, ": {message}")?;
        }
        if let Some(param) = &self.param {
            write!(f, " (parameter: {param})")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A header can hold a cookie, and the body can repeat a part of the request.
        f.debug_struct("ServiceError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("message", &self.message)
            .field("param", &self.param)
            .finish_non_exhaustive()
    }
}

impl std::error::Error for ServiceError {}

/// The answer began and did not come to its end. It is a detail of the error.
///
/// The parts that came are not a complete answer. A call of a tool in them can be cut.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Interrupted {
    /// The id of the answer, when it was known. The service may still work on it or keep it.
    pub response_id: Option<String>,
    /// How many events came before.
    pub events: usize,
}

impl Interrupted {
    /// An answer without an id.
    pub(crate) fn after(events: usize) -> Self {
        Self {
            response_id: None,
            events,
        }
    }
}

/// The content filter of the service stopped a request. It is a detail of the error.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContentFilterError {
    /// The field of the request that the filter stopped.
    pub param: Option<String>,
    /// Why it stopped.
    pub code: ContentFilterCode,
    /// What each check of the filter found, by its name.
    pub results: BTreeMap<String, ContentFilterResult>,
}

/// Why the content filter stopped a request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ContentFilterCode {
    /// The request breaks the policy for responsible AI. The service also means this when it gives no code.
    #[default]
    ResponsibleAiPolicyViolation,
    /// The content was filtered.
    ContentFiltered,
    /// A code that this version does not know. [`ServiceError::body`] has it.
    Unknown,
}

impl ContentFilterCode {
    /// The name that the service uses.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ResponsibleAiPolicyViolation => "ResponsibleAIPolicyViolation",
            Self::ContentFiltered => "ContentFiltered",
            Self::Unknown => "Unknown",
        }
    }

    fn read(name: Option<&Value>) -> Self {
        let Some(name) = name else {
            return Self::default();
        };
        let known = [Self::ResponsibleAiPolicyViolation, Self::ContentFiltered];
        let known = known.into_iter().find(|code| name == code.as_str());
        known.unwrap_or(Self::Unknown)
    }
}

/// What one check of the content filter found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContentFilterResult {
    /// The check stopped the content.
    pub filtered: bool,
    /// The check found what it looks for.
    pub detected: bool,
    /// How serious the content is.
    pub severity: ContentFilterSeverity,
}

/// How serious a content is for the filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContentFilterSeverity {
    /// No problem.
    #[default]
    Safe,
    /// A small problem.
    Low,
    /// A problem.
    Medium,
    /// A serious problem.
    High,
    /// A name that this version does not know.
    Other(String),
}

impl ContentFilterError {
    fn read(error: &Value) -> Self {
        let inner = error.field("innererror");
        let results = inner.and_then(|inner| inner.field("content_filter_result")?.as_object());
        let check = |result: &Value| {
            let is = |key| result.field(key).and_then(Value::as_bool) == Some(true);
            ContentFilterResult {
                filtered: is("filtered"),
                detected: is("detected"),
                severity: match result.text("severity") {
                    None | Some("safe") => ContentFilterSeverity::Safe,
                    Some("low") => ContentFilterSeverity::Low,
                    Some("medium") => ContentFilterSeverity::Medium,
                    Some("high") => ContentFilterSeverity::High,
                    Some(other) => ContentFilterSeverity::Other(other.to_owned()),
                },
            }
        };
        Self {
            param: error.name("param"),
            code: ContentFilterCode::read(inner.and_then(|inner| inner.field("code"))),
            results: results
                .into_iter()
                .flatten()
                .map(|(name, result)| (name.clone(), check(result)))
                .collect(),
        }
    }
}

/// The error for a status that is not a success.
///
/// The cause is a [`ServiceError`]. When the content filter stopped the request, the kind is
/// [`ErrorKind::ChatClientContentFilter`], and the error has a [`ContentFilterError`] as a detail.
#[must_use]
pub fn service_error(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> Error {
    let cause = ServiceError {
        status: Some(status),
        headers: headers.clone(),
        ..ServiceError::read(&body_value(body))
    };
    if status == StatusCode::BAD_REQUEST && cause.code.as_deref() == Some("content_filter") {
        let message = format!("The service encountered a content error: {cause}");
        return Error::new(ErrorKind::ChatClientContentFilter, message)
            .with_detail(ContentFilterError::read(&cause.body))
            .with_source(cause);
    }
    failed(cause)
}

/// The JSON of a body. The page or the plain text of a gateway becomes a text.
pub(crate) fn body_value(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or_else(|_| {
        let text = String::from_utf8_lossy(body);
        match text.trim() {
            "" => Value::Null,
            text => text.into(),
        }
    })
}

/// The start of a text. A page of a gateway is too long for a message; `ServiceError::body` has all of it.
fn shortened(text: &str) -> String {
    match text.char_indices().nth(500) {
        Some((end, _)) => format!("{}...", text.get(..end).unwrap_or_default()),
        None => text.to_owned(),
    }
}

/// The error for a request without an answer.
#[must_use]
pub fn no_answer(error: TransportError) -> Error {
    failed(error)
}

/// The error of a call, with its cause.
pub(crate) fn failed(cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    let message = format!("The service failed to complete the prompt: {cause}");
    Error::new(ErrorKind::ChatClient, message).with_source(cause)
}

/// The service sent something that is not an answer.
pub(crate) fn unreadable(cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    let message = format!(
        "The service failed to complete the prompt: its answer has an unknown form: {cause}"
    );
    Error::new(ErrorKind::ChatClientInvalidResponse, message).with_source(cause)
}

/// The body ended before the answer did.
pub(crate) fn interrupted(detail: Interrupted, cause: Option<TransportError>) -> Error {
    let mut message = String::from(
        "The service failed to complete the prompt: the answer was cut before its end",
    );
    if let Some(cause) = &cause {
        message.push_str(": ");
        message.push_str(&cause.to_string());
    }
    let error = Error::new(ErrorKind::ChatClient, message).with_detail(detail);
    match cause {
        Some(cause) => error.with_source(cause),
        None => error,
    }
}

pub(super) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?.trim();
    Some(value).filter(|value| !value.is_empty())
}

pub(super) fn request_id(headers: &HeaderMap) -> Option<&str> {
    let names = [
        "x-request-id",
        "apim-request-id",
        "x-ms-request-id",
        "request-id",
    ];
    names.into_iter().find_map(|name| header(headers, name))
}
