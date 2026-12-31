//! What the service sends back.

use std::error::Error as _;

use agent_framework_core::embedding::{Embedding, Vector};
use agent_framework_core::types::{Error, ErrorKind, Result, UsageDetails};
use agent_framework_transport::{ServiceError, TransportError};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Body {
    data: Vec<Item>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Item {
    index: usize,
    embedding: Numbers,
}

/// The service sends text when the option `encoding_format` is `base64`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Numbers {
    List(Vec<f32>),
    Base64(String),
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: Option<i64>,
    total_tokens: Option<i64>,
}

/// The embeddings of one request, in the order of its texts, and its cost.
pub(crate) struct Answer {
    pub(crate) embeddings: Vec<Embedding>,
    pub(crate) usage: Option<UsageDetails>,
}

/// Reads the body of an answer for so many texts.
pub(crate) fn read(body: &[u8], texts: usize, model: &str) -> Result<Answer> {
    let mut body: Body = serde_json::from_slice(body).map_err(|error| {
        invalid("NVIDIA returned an answer that is not a list of embeddings.").with_source(error)
    })?;
    body.data.sort_unstable_by_key(|item| item.index);
    let is_complete = body.data.iter().map(|item| item.index).eq(0..texts);
    if !is_complete {
        // A vector at the wrong place would belong to another text, and nobody would see it.
        let text = format!(
            "NVIDIA returned {} embeddings for {texts} inputs, or not one for each of them.",
            body.data.len()
        );
        return Err(invalid(&text));
    }
    let model = body.model.as_deref().unwrap_or(model);
    let embedding = |item: Item| {
        let vector = vector(item.embedding, item.index)?;
        Ok(Embedding::new(Vector::F32(vector)).model(model))
    };
    let embeddings = body.data.into_iter().map(embedding);
    let usage = body.usage.map(|usage| {
        let counts = [
            (UsageDetails::INPUT, usage.prompt_tokens),
            (UsageDetails::TOTAL, usage.total_tokens),
        ];
        let known = counts.into_iter().filter(|(_, count)| count.is_some());
        known.collect::<UsageDetails>()
    });
    Ok(Answer {
        embeddings: embeddings.collect::<Result<_>>()?,
        usage: usage.filter(|usage| !usage.is_empty()),
    })
}

fn vector(numbers: Numbers, index: usize) -> Result<Vec<f32>> {
    let text = match numbers {
        Numbers::List(numbers) => return Ok(numbers),
        Numbers::Base64(text) => text,
    };
    let wrong = |why: String| {
        invalid(&format!(
            "The base64 embedding returned for input index {index} could not be decoded: {why}"
        ))
    };
    let bytes = STANDARD
        .decode(text)
        .map_err(|error| wrong(error.to_string()))?;
    let (numbers, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        let why = format!("{} bytes are not a list of 32 bit numbers", bytes.len());
        return Err(wrong(why));
    }
    Ok(numbers
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect())
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

/// The error for a status that is no success. The cause is a [`ServiceError`].
pub(crate) fn refused(status: StatusCode, headers: HeaderMap, body: Vec<u8>) -> Error {
    let json: Value = serde_json::from_slice(&body).unwrap_or_default();
    // The gateway, the model and the container each have a form of their own.
    let places = ["/message", "/error/message", "/error", "/detail"];
    let message = places
        .iter()
        .find_map(|place| json.pointer(place)?.as_str());
    let message = message.map(str::to_owned);
    let cause = ServiceError::new(status, headers, body).with_message(message);
    let kind = match status.as_u16() {
        401 | 403 => ErrorKind::IntegrationInvalidAuth,
        // The same request can work later.
        408 | 429 => ErrorKind::Integration,
        400..500 => ErrorKind::IntegrationInvalidRequest,
        _ => ErrorKind::Integration,
    };
    Error::new(kind, format!("NVIDIA embeddings request failed: {cause}")).with_source(cause)
}

/// The error for a request without an answer.
pub(crate) fn failed(cause: TransportError) -> Error {
    let mut text = format!("NVIDIA embeddings request failed: {cause}");
    if let Some(reason) = cause.source() {
        text = format!("{text}: {reason}");
    }
    Error::new(ErrorKind::Integration, text).with_source(cause)
}
