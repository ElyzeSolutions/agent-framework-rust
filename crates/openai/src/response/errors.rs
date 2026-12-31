//! What went wrong with a request or an answer, as typed values.
//!
//! Each error of the framework here has one of these values. A caller finds it with
//! [`Error::downcast_ref`](agent_framework_core::types::Error::downcast_ref) or
//! [`Error::detail`](agent_framework_core::types::Error::detail).

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, ErrorKind};
pub use agent_framework_transport::ServiceError;
use agent_framework_transport::TransportError;
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use super::json::{Fields, is_said};

/// How the text of an error inside of an answer starts.
const STREAMING: &str = "OpenAI streaming error";

/// Reads an event or a body with an error. The details are in the field `error`, or beside it.
pub(crate) fn read_error(body: &Value) -> ServiceError {
    let Some(error) = body.field("error").filter(|error| is_said(error)) else {
        return error_of(body);
    };
    let (mut inner, outer) = (error_of(error), error_of(body));
    inner.code = inner.code.or(outer.code);
    inner.message = inner.message.or(outer.message);
    inner.param = inner.param.or(outer.param);
    inner
}

/// Reads the error object of the service.
pub(crate) fn error_of(error: &Value) -> ServiceError {
    let code = error.field("code").map(|code| match code {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    });
    // Services with FastAPI say what is wrong in `detail`.
    let message = error.filled("message").or_else(|| error.filled("detail"));
    // A text is the page or the plain text of a gateway.
    let text = error.as_str().unwrap_or_default().to_owned();
    let mut cause = ServiceError::new(None, HeaderMap::new(), text)
        .with_code(code)
        .with_message(message.map(str::to_owned))
        .with_param(error.name("param"))
        .with_start(STREAMING);
    if !error.is_string() && !error.is_null() {
        cause.body = error.to_string().into();
    }
    cause
}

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
    let body = body_value(body);
    let mut cause = read_error(&body);
    cause.status = Some(status);
    cause.headers = headers.clone();
    if status == StatusCode::BAD_REQUEST && cause.code.as_deref() == Some("content_filter") {
        let message = format!("The service encountered a content error: {cause}");
        let error = body.field("error").filter(|error| is_said(error));
        return Error::new(ErrorKind::ChatClientContentFilter, message)
            .with_detail(ContentFilterError::read(error.unwrap_or(&body)))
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
