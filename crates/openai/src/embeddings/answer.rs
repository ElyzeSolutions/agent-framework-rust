//! Reads the vectors of an answer.

use std::fmt;

use agent_framework_core::embedding::{Embedding, Embeddings};
use agent_framework_core::types::{Error, ErrorKind, Result, UsageDetails};
use base64::engine::general_purpose::STANDARD;
use base64::{DecodeError, Engine as _};
use serde::de::{Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::response::errors::error_of;
use crate::response::json::Fields;
use crate::response::repair::or_absent;

#[derive(Deserialize)]
struct Body {
    data: Option<Vec<Item>>,
    #[serde(default, deserialize_with = "or_absent")]
    model: Option<String>,
    usage: Option<Value>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default, deserialize_with = "or_absent")]
    index: Option<usize>,
    embedding: Numbers,
}

/// A vector: a list of numbers, or a text with their bytes.
enum Numbers {
    List(Vec<f32>),
    Bytes(Result<Vec<u8>, DecodeError>),
}

impl<'de> Deserialize<'de> for Numbers {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        source.deserialize_any(NumbersVisitor)
    }
}

/// Reads each number at its place, because an answer can have millions of them.
struct NumbersVisitor;

impl<'de> Visitor<'de> for NumbersVisitor {
    type Value = Numbers;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of numbers or a base64 text")
    }

    fn visit_str<E>(self, text: &str) -> Result<Numbers, E> {
        Ok(Numbers::Bytes(STANDARD.decode(text)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Numbers, A::Error> {
        let mut numbers = Vec::new();
        while let Some(number) = items.next_element::<f32>()? {
            if !number.is_finite() {
                return Err(A::Error::custom("a number is too large for a vector"));
            }
            numbers.push(number);
        }
        Ok(Numbers::List(numbers))
    }
}

/// Reads the answer to a request with so many texts. `asked` is the model of the request. It counts when the service names none.
pub(super) fn read(body: &[u8], texts: usize, asked: &str) -> Result<Embeddings> {
    let body: Body = serde_json::from_slice(body)
        .map_err(|error| invalid(format!("it has an unknown form: {error}")).with_source(error))?;
    let Some(data) = body.data else {
        // A gateway can send an error with a status of success.
        return Err(match body.error.filter(|error| !error.is_null()) {
            Some(error) => {
                let cause = error_of(&error);
                let text = format!("The service failed to make the embeddings: {cause}");
                Error::new(ErrorKind::Integration, text).with_source(cause)
            }
            None => invalid("it has no list of vectors"),
        });
    };
    let model = body.model.as_deref().filter(|model| !model.is_empty());
    let model = model.unwrap_or(asked);
    let items = data.into_iter().enumerate();
    // A service that leaves the number out sends the vectors in the order of the texts.
    let mut items: Vec<_> = items
        .map(|(place, item)| (item.index.unwrap_or(place), item.embedding))
        .collect();
    items.sort_by_key(|(index, _)| *index);
    let is_complete = items.iter().map(|(index, _)| *index).eq(0..texts);
    let count = items.len();
    let vector = |(index, numbers)| Ok(Embedding::new(vector(index, numbers)?).model(model));
    let embeddings = items.into_iter().map(vector).collect::<Result<_>>()?;
    if !is_complete {
        // Nobody would see that a vector belongs to another text.
        let text = format!("it has {count} vectors for {texts} texts, or not one for each text");
        return Err(invalid(text));
    }
    let mut embeddings = Embeddings::new(embeddings);
    embeddings.usage = body.usage.as_ref().and_then(usage);
    Ok(embeddings)
}

fn vector(index: usize, numbers: Numbers) -> Result<Vec<f32>> {
    let bytes = match numbers {
        Numbers::List(numbers) => return Ok(numbers),
        Numbers::Bytes(bytes) => bytes,
    };
    let bytes = bytes.map_err(|error| {
        let text = format!(
            "The base64 embedding returned for input index {index} could not be decoded: {error}"
        );
        Error::new(ErrorKind::IntegrationInvalidResponse, text).with_source(error)
    })?;
    let (numbers, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        let text = format!(
            "Base64 encoded embedding for input index {index} decoded to {} bytes, which cannot be split into 4-byte little-endian \
             floats. The response payload is malformed.",
            bytes.len()
        );
        return Err(Error::new(ErrorKind::IntegrationInvalidResponse, text));
    }
    let numbers = numbers.iter().map(|bytes| f32::from_le_bytes(*bytes));
    let numbers: Vec<_> = numbers.collect();
    if numbers.iter().all(|number| number.is_finite()) {
        return Ok(numbers);
    }
    let text = format!("the vector for input index {index} has a number that is not finite");
    Err(invalid(text))
}

/// The counts of the request. A count that the service did not send stays absent.
fn usage(usage: &Value) -> Option<UsageDetails> {
    let mut details = UsageDetails::new();
    for (name, count) in [
        (UsageDetails::INPUT, "prompt_tokens"),
        (UsageDetails::TOTAL, "total_tokens"),
    ] {
        if let Some(count) = usage.number(count) {
            details.set(name, count);
        }
    }
    (!details.is_empty()).then_some(details)
}

fn invalid(what: impl fmt::Display) -> Error {
    let text = format!("The service sent an answer that nobody can use: {what}.");
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}
