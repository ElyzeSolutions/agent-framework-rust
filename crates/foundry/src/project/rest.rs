//! Requests to a project that are no model calls: JSON in, JSON out.

use std::fmt::Write as _;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_openai::response::{ServiceError, service_error};
use agent_framework_transport::{Transport, TransportError, TransportRequest};
use http::header::{ACCEPT, CONTENT_TYPE};
use http::{HeaderName, HeaderValue, Method};
use serde_json::Value;

use super::FoundryProject;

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
