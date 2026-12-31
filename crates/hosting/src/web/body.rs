//! Reads the body of a request.

use std::time::Duration;

use axum::body::Body;
use futures_util::StreamExt as _;
use http::header;
use http::request::Parts;
use serde::de::DeserializeOwned;

use crate::{HostError, HostResult};

/// The limits of a router.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebLimits {
    /// The most bytes of a body. A larger one gets the status 413.
    pub body: usize,
    /// How long a stream of events may be silent. Then it gets a comment, which each client skips. So a proxy does not close it while a
    /// tool works, and the server sees that the caller is gone.
    pub silence: Duration,
}

impl Default for WebLimits {
    /// 20 MiB, 15 seconds.
    fn default() -> Self {
        Self {
            body: 20 * 1024 * 1024,
            silence: Duration::from_secs(15),
        }
    }
}

/// Reads the whole body.
///
/// # Errors
///
/// The body is too large, or the caller did not send all of it.
pub async fn read_body(parts: &Parts, body: Body, limits: &WebLimits) -> HostResult<Vec<u8>> {
    let length = parts.headers.get(header::CONTENT_LENGTH);
    let length = length.and_then(|length| length.to_str().ok()?.parse::<usize>().ok());
    if length.is_some_and(|length| length > limits.body) {
        return Err(HostError::too_large(limits.body));
    }
    let mut bytes = Vec::new();
    let mut body = body.into_data_stream();
    while let Some(part) = body.next().await {
        let part = part.map_err(|_| HostError::invalid("The body of the request broke off."))?;
        if part.len() > limits.body - bytes.len() {
            return Err(HostError::too_large(limits.body));
        }
        bytes.extend_from_slice(&part);
    }
    Ok(bytes)
}

/// Reads a body with JSON.
///
/// # Errors
///
/// The body is too large, or it has not the JSON that the server needs.
pub async fn read_json<T: DeserializeOwned>(
    parts: &Parts,
    body: Body,
    limits: &WebLimits,
) -> HostResult<T> {
    let bytes = read_body(parts, body, limits).await?;
    serde_json::from_slice(&bytes).map_err(|error| {
        // The place says enough. The text of the error can have a part of the body.
        let (line, column) = (error.line(), error.column());
        let text = if error.is_data() {
            format!("The JSON of the request has a wrong form at line {line}, column {column}.")
        } else {
            format!("The request is not valid JSON at line {line}, column {column}.")
        };
        HostError::invalid(text)
    })
}
