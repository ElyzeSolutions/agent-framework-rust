//! Decisions: closed questions with probabilities as answers.
//!
//! A question asks for yes or no, for one of some candidates, or for a place on a scale. The answer is no text that a program must
//! read: it has a probability for each possible outcome. [`DecisionClient`] is the contract. The crate
//! `agent-framework-rust-clients` has layers around a client, and definitions that give a value of a Rust type.

mod answer;
mod client;
mod question;
mod request;

use std::fmt;

use agent_framework_types::{Content, Error, ErrorKind, JsonMap};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use answer::{
    DecisionAnswer, DecisionProbability, DecisionResponse, DecisionValue, UnansweredReason,
};
pub use client::{DecisionClient, DecisionClientInfo};
pub use question::{DecisionForm, DecisionItem, DecisionQuestion};
pub use request::DecisionRequest;

use crate::values::Names;

/// What a question asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DecisionKind {
    /// Yes or no.
    #[serde(alias = "binary")]
    Binary,
    /// One of some candidates without an order.
    #[serde(alias = "choice")]
    Choice,
    /// A place on a scale.
    #[serde(alias = "score")]
    Score,
}

impl fmt::Display for DecisionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Binary => "binary",
            Self::Choice => "choice",
            Self::Score => "score",
        })
    }
}

/// What a caller wants from a decision client.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DecisionOptions {
    /// The model. Without it the client uses its own one.
    #[serde(
        default,
        rename = "modelId",
        alias = "model",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<String>,
    /// Options of one provider.
    #[serde(
        default,
        rename = "additionalProperties",
        alias = "additional_properties",
        skip_serializing_if = "JsonMap::is_empty"
    )]
    pub additional_properties: JsonMap,
}

/// The options of one provider can hold headers with a credential, so only their names are shown.
impl fmt::Debug for DecisionOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecisionOptions")
            .field("model", &self.model)
            .field("additional_properties", &Names(&self.additional_properties))
            .finish()
    }
}

impl DecisionOptions {
    /// No wishes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the model.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Sets an option of one provider.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.additional_properties.insert(name.into(), value.into());
        self
    }
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// True without any content, and when each one is a text without a letter.
fn is_blank(contents: &[Content]) -> bool {
    let is_blank = |content: &Content| content.as_text().is_some_and(|text| text.trim().is_empty());
    contents.iter().all(is_blank)
}
