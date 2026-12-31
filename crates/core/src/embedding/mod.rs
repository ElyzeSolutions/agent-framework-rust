//! Embeddings: a text or an image as a vector.
//!
//! [`EmbeddingClient`] is the contract. The crate `agent-framework-rust-vectors` has layers around a client, for example a cache.

mod bits;
mod client;
mod element;
mod json;
mod vector;

use std::fmt;
use std::ops::Deref;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result, UsageDetails};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use bits::Bits;
pub use client::{EmbeddingClient, EmbeddingClientExt, EmbeddingClientInfo, IntoInputs};
pub use element::Element;
pub use vector::Vector;

use crate::values::Names;

/// What a caller wants from an embedding client.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingOptions {
    /// The model. Without it the client uses its own one.
    #[serde(
        default,
        rename = "modelId",
        alias = "model",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<String>,
    /// The number of dimensions. Not every model can change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<usize>,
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
impl fmt::Debug for EmbeddingOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmbeddingOptions")
            .field("model", &self.model)
            .field("dimensions", &self.dimensions)
            .field("additional_properties", &Names(&self.additional_properties))
            .finish()
    }
}

impl EmbeddingOptions {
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

    /// Sets the number of dimensions.
    #[must_use]
    pub fn dimensions(mut self, dimensions: usize) -> Self {
        self.dimensions = Some(dimensions);
        self
    }

    /// Sets an option of one provider.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.additional_properties.insert(name.into(), value.into());
        self
    }

    /// Checks what no provider can do. A client calls it before it sends the request.
    ///
    /// # Errors
    ///
    /// The number of dimensions is 0.
    pub fn check(&self) -> Result<()> {
        if self.dimensions == Some(0) {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Embedding dimensions must be greater than zero.",
            ));
        }
        Ok(())
    }
}

/// One vector, with what is known about it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Embedding {
    /// The vector.
    pub vector: Vector,
    /// The model that made it.
    pub model: Option<String>,
    /// The number of dimensions that the service named.
    pub given_dimensions: Option<usize>,
    /// When it was made, as in RFC 3339.
    pub created_at: Option<String>,
    /// More values of the provider.
    pub additional_properties: JsonMap,
}

impl Embedding {
    /// Only a vector.
    pub fn new(vector: impl Into<Vector>) -> Self {
        Self {
            vector: vector.into(),
            model: None,
            given_dimensions: None,
            created_at: None,
            additional_properties: JsonMap::new(),
        }
    }

    /// Sets the model that made it.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// The number of dimensions: the one that the service named, or else the length of the vector.
    #[must_use]
    pub fn dimensions(&self) -> Option<usize> {
        self.given_dimensions.or_else(|| self.vector.dimensions())
    }
}

impl<T: Into<Vector>> From<T> for Embedding {
    fn from(vector: T) -> Self {
        Self::new(vector)
    }
}

/// The answer of an embedding client: one embedding for each input, in the same order. It reads like a list.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Embeddings {
    /// The embeddings.
    pub items: Vec<Embedding>,
    /// The options of the request.
    pub options: Option<EmbeddingOptions>,
    /// The tokens of the request.
    pub usage: Option<UsageDetails>,
    /// More values of the provider.
    pub additional_properties: JsonMap,
}

impl Embeddings {
    /// Only the vectors.
    #[must_use]
    pub fn new(items: Vec<Embedding>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }

    /// Sets the tokens of the request.
    #[must_use]
    pub fn with_usage(mut self, usage: UsageDetails) -> Self {
        self.usage = Some(usage);
        self
    }

    /// Sets the options of the request.
    #[must_use]
    pub fn with_options(mut self, options: EmbeddingOptions) -> Self {
        self.options = Some(options);
        self
    }
}

impl Deref for Embeddings {
    type Target = [Embedding];

    fn deref(&self) -> &[Embedding] {
        &self.items
    }
}

impl<T: Into<Embedding>> FromIterator<T> for Embeddings {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self::new(items.into_iter().map(Into::into).collect())
    }
}

impl Extend<Embedding> for Embeddings {
    fn extend<I: IntoIterator<Item = Embedding>>(&mut self, items: I) {
        self.items.extend(items);
    }
}

impl IntoIterator for Embeddings {
    type Item = Embedding;
    type IntoIter = std::vec::IntoIter<Embedding>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

impl<'a> IntoIterator for &'a Embeddings {
    type Item = &'a Embedding;
    type IntoIter = std::slice::Iter<'a, Embedding>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}
