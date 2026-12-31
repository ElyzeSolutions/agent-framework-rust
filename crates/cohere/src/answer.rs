//! What Cohere sends back.

use std::error::Error as _;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{ServiceError, TransportError};
use http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Body {
    embeddings: Option<Lists>,
    meta: Option<Meta>,
}

#[derive(Deserialize)]
struct Lists {
    float: Option<Vec<Vec<f32>>>,
}

#[derive(Deserialize)]
struct Meta {
    billed_units: Option<Units>,
}

#[derive(Deserialize)]
struct Units {
    input_tokens: Option<f64>,
    image_tokens: Option<f64>,
}

/// The vectors of one request, and the tokens of its texts and its images.
pub(crate) struct Answer {
    pub(crate) vectors: Vec<Vec<f32>>,
    pub(crate) tokens: Option<i64>,
}

/// Reads the body of an answer for so many inputs.
pub(crate) fn read(body: &[u8], inputs: usize) -> Result<Answer> {
    let body: Body = serde_json::from_slice(body).map_err(|error| {
        let text = "Cohere returned an answer that is not a list of float embeddings.";
        Error::new(ErrorKind::IntegrationInvalidResponse, text).with_source(error)
    })?;
    let vectors = body.embeddings.and_then(|lists| lists.float);
    let received = vectors.as_ref().map(Vec::len);
    let vectors = vectors.filter(|vectors| vectors.len() == inputs);
    let vectors = vectors.ok_or_else(|| {
        let received = received.map_or_else(|| "no".to_owned(), |count| count.to_string());
        let text = format!("Cohere returned {received} float embeddings for {inputs} inputs.");
        Error::new(ErrorKind::IntegrationInvalidResponse, text)
    })?;
    // The parser makes an infinite number of one that is too large, except with its feature `float_roundtrip`.
    if !vectors.iter().flatten().all(|number| number.is_finite()) {
        let text = "Cohere returned a number that is too large for a vector.";
        return Err(Error::new(ErrorKind::IntegrationInvalidResponse, text));
    }
    let units = body.meta.and_then(|meta| meta.billed_units);
    // Cohere counts texts and images apart. Both are input of the model.
    let tokens = units.and_then(|units| {
        let counts = [units.input_tokens, units.image_tokens];
        // Without one of them, the sum would be wrong.
        let counts: Option<Vec<_>> = counts.into_iter().flatten().map(whole).collect();
        counts?.into_iter().reduce(i64::saturating_add)
    });
    Ok(Answer { vectors, tokens })
}

/// `None`: no integer can hold the number.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a count of tokens has no fraction, and the check keeps it inside of the range"
)]
fn whole(count: f64) -> Option<i64> {
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    (-LIMIT..LIMIT).contains(&count).then_some(count as i64)
}

/// The error for a status that is no success. The cause is a [`ServiceError`].
pub(crate) fn refused(status: StatusCode, headers: HeaderMap, body: Vec<u8>) -> Error {
    let json: Value = serde_json::from_slice(&body).unwrap_or_default();
    let message = json.get("message").and_then(Value::as_str);
    let message = message.map(str::to_owned);
    let cause = ServiceError::new(status, headers, body).with_message(message);
    let kind = match status.as_u16() {
        401 | 403 => ErrorKind::IntegrationInvalidAuth,
        // The same request can work later.
        408 | 429 => ErrorKind::Integration,
        400..500 => ErrorKind::IntegrationInvalidRequest,
        _ => ErrorKind::Integration,
    };
    let mut text = format!(
        "Cohere embeddings request failed with status {}",
        status.as_u16()
    );
    if let Some(message) = &cause.message {
        text = format!("{text}: {message}");
    }
    Error::new(kind, text).with_source(cause)
}

/// The error for a request without an answer.
pub(crate) fn failed(cause: TransportError) -> Error {
    let mut text = format!("Cohere embeddings request failed: {cause}");
    // For example why there is no token.
    if let Some(reason) = cause.source() {
        text = format!("{text}: {reason}");
    }
    Error::new(ErrorKind::Integration, text).with_source(cause)
}
