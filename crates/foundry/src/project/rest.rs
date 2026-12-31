//! Requests to a project that are no model calls: JSON in, JSON out.

use std::fmt::Write as _;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_openai::response::{ServiceError, service_error};
use agent_framework_transport::{Transport, TransportError, TransportErrorKind, TransportRequest};
use http::header::{ACCEPT, CONTENT_TYPE};
use http::{HeaderName, HeaderValue, Method};
use serde_json::Value;
use tokio::time::sleep;

use super::FoundryProject;

/// How often one question is asked when the service has a short problem.
const TRIES: u32 = 3;

const LONGEST_BODY: usize = 64 * 1024 * 1024;

impl FoundryProject {
    /// Sends one request to a path below the project. An empty answer is `null`.
    pub(crate) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        headers: &[(&'static str, &'static str)],
    ) -> Result<Value> {
        call(&*self.0.transport, method, path, body, headers).await
    }

    /// Reads something that a long work waits for. A short problem of the connection does not end that work, so the same question comes
    /// again after a pause.
    pub(crate) async fn ask(
        &self,
        path: &str,
        headers: &[(&'static str, &'static str)],
        pause: Duration,
        longest: Duration,
    ) -> Result<Value> {
        let mut tries = 1;
        loop {
            let error = match self.call(Method::GET, path, None, headers).await {
                Ok(found) => return Ok(found),
                Err(error) if tries < TRIES && is_short(&error) => error,
                Err(error) => return Err(error),
            };
            tracing::debug!(%error, tries, "the service has a problem, so the same question comes again");
            tries += 1;
            let wanted = error.downcast_ref::<ServiceError>();
            let wanted = wanted
                .and_then(ServiceError::retry_after)
                .unwrap_or(Duration::ZERO);
            sleep(pause.max(wanted).min(longest)).await;
        }
    }
}

/// Sends one request over this connection. An empty answer is `null`.
pub(crate) async fn call(
    transport: &dyn Transport,
    method: Method,
    path: &str,
    body: Option<&Value>,
    headers: &[(&'static str, &'static str)],
) -> Result<Value> {
    let bytes = body.map(serde_json::to_vec).transpose()?;
    let json = HeaderValue::from_static("application/json");
    let mut request = TransportRequest::new(method, path, bytes.unwrap_or_default());
    if body.is_some() {
        request.headers.insert(CONTENT_TYPE, json.clone());
    }
    request.headers.insert(ACCEPT, json);
    for (name, value) in headers {
        let name = HeaderName::from_static(name);
        let value = HeaderValue::from_static(value);
        request.headers.insert(name, value);
    }
    exchange(transport, request).await
}

/// Sends one request and reads the JSON of the answer. An empty answer is `null`.
pub(crate) async fn exchange(
    transport: &dyn Transport,
    request: TransportRequest,
) -> Result<Value> {
    let answer = transport.send(request).await.map_err(no_answer)?;
    let body = answer.body.read(LONGEST_BODY).await.map_err(no_answer);
    if !answer.status.is_success() {
        let body = body.unwrap_or_default();
        return Err(refused(&service_error(
            answer.status,
            &answer.headers,
            &body,
        )));
    }
    let body = body?;
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&body).map_err(|error| {
        let text = "The Foundry project answered with something that is not JSON.";
        Error::new(ErrorKind::Integration, text).with_source(error)
    })
}

/// True for a problem that can be gone a moment later.
fn is_short(error: &Error) -> bool {
    if let Some(error) = error.downcast_ref::<ServiceError>() {
        let status = error.status.map(|status| status.as_u16());
        return matches!(status, Some(408 | 429 | 500..=599));
    }
    let kind = error
        .downcast_ref::<TransportError>()
        .map(TransportError::kind);
    matches!(
        kind,
        Some(
            TransportErrorKind::Connect
                | TransportErrorKind::Interrupted
                | TransportErrorKind::TimedOut
                | TransportErrorKind::Busy
        )
    )
}

fn no_answer(error: TransportError) -> Error {
    let text = format!("The Foundry project gave no answer: {error}");
    Error::new(ErrorKind::Integration, text).with_source(error)
}

/// The refusal of a project. [`Error::downcast_ref`] finds the [`ServiceError`] with the status.
fn refused(error: &Error) -> Error {
    let Some(cause) = error.downcast_ref::<ServiceError>() else {
        return Error::new(ErrorKind::Integration, error.message()).with_source(error.clone());
    };
    let text = format!("The Foundry project refused the request: {cause}");
    Error::new(ErrorKind::Integration, text).with_source(cause.clone())
}

/// Writes a text so that it can be one part of a path.
pub(crate) fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            // Writing to a text never fails.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
