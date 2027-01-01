//! Turns the answers of Gemini into answers of the framework.

mod answer;
mod continuation;
mod parts;
mod stream;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use serde_json::Value;

use answer::late_usage;
pub(crate) use answer::{Reader, confirmed};
pub(crate) use continuation::{Next, Whole};
pub(crate) use parts::{generated_id, normal_base64};
pub(crate) use stream::read as read_stream;

use crate::errors::Words;

pub(crate) const CHAT: Words = Words {
    failed: (ErrorKind::ChatClient, "Gemini chat request failed"),
    refused_login: (
        ErrorKind::ChatClientInvalidAuth,
        "Gemini authentication failed",
    ),
    wrong_request: (
        ErrorKind::ChatClientInvalidRequest,
        "Invalid Gemini request",
    ),
};

/// One part of an answer as Gemini sent it.
///
/// It is in the raw value of a content. When the content goes back to Gemini, the fields that the framework does not know go with it.
#[derive(Clone, PartialEq)]
pub struct GeminiPart(pub Arc<JsonMap>);

/// An answer, or one event of a stream, as Gemini sent it. It has what the framework has no field for, for example the sources of a
/// search in `groundingMetadata`.
#[derive(Clone, PartialEq)]
pub struct GeminiAnswer(pub Arc<Value>);

/// An answer holds the words of a conversation, so only its name is shown.
impl fmt::Debug for GeminiAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GeminiAnswer(..)")
    }
}

/// A part holds the words of a conversation, so only its name is shown.
impl fmt::Debug for GeminiPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GeminiPart(..)")
    }
}

/// The service sent something that is not an answer.
pub(crate) fn unreadable(cause: serde_json::Error) -> Error {
    let text = format!("Gemini chat request failed: the answer has an unknown form: {cause}");
    Error::new(ErrorKind::ChatClientInvalidResponse, text).with_source(cause)
}

/// The service sent an answer that nobody can use.
pub(crate) fn invalid(what: &str) -> Error {
    let text = format!("Gemini chat request failed: {what}");
    Error::new(ErrorKind::ChatClientInvalidResponse, text)
}

/// The service cut the answer and gave the token that this very piece began with. To follow it would never end.
pub(crate) fn stuck() -> Error {
    invalid("the next piece of the answer has the token of the piece before")
}

/// The first candidate. The client asks for one, so there is no other.
pub(crate) fn candidate(answer: &Value) -> Option<&Value> {
    answer.get("candidates")?.get(0)
}

/// A text field. An empty text counts as missing.
pub(crate) fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    let text = value.get(name)?.as_str()?;
    Some(text).filter(|text| !text.is_empty())
}
