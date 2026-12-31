//! The contract of an embedding client.

use std::fmt;
use std::sync::Arc;

use agent_framework_types::{Content, Error, ErrorKind, Result, ShownUri};

use super::{Embedding, EmbeddingOptions, Embeddings, Vector};
use crate::BoxFuture;

/// Turns texts or images into vectors.
///
/// ```
/// use agent_framework_core::BoxFuture;
/// use agent_framework_core::types::{Content, Result};
/// use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
///
/// /// Counts the letters. Good enough for a test.
/// struct Letters;
///
/// impl EmbeddingClient for Letters {
///     fn embed<'a>(
///         &'a self,
///         inputs: &'a [Content],
///         _options: &'a EmbeddingOptions,
///     ) -> BoxFuture<'a, Result<Embeddings>> {
///         Box::pin(async move {
///             let letters = |input: &Content| input.as_text().unwrap_or_default().len() as f32;
///             Ok(inputs.iter().map(|input| [letters(input), 1.0]).collect())
///         })
///     }
/// }
/// ```
pub trait EmbeddingClient: Send + Sync {
    /// Gives one embedding for each input, in the same order.
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>>;

    /// What the client is, for traces and for the key of a cache.
    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::default()
    }
}

/// What an embedding client is.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EmbeddingClientInfo {
    /// The name of the provider, for example `openai`.
    pub provider: Option<String>,
    /// The address of the service.
    pub url: Option<String>,
    /// The model for a request without one.
    pub default_model: Option<String>,
    /// The number of dimensions for a request without one.
    pub default_dimensions: Option<usize>,
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for EmbeddingClientInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmbeddingClientInfo")
            .field("provider", &self.provider)
            .field("url", &self.url.as_deref().map(ShownUri))
            .field("default_model", &self.default_model)
            .field("default_dimensions", &self.default_dimensions)
            .finish()
    }
}

impl EmbeddingClientInfo {
    /// Only the name of the provider.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: Some(provider.into()),
            ..Self::default()
        }
    }

    /// Sets the address of the service.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Sets the model for a request without one.
    #[must_use]
    pub fn default_model(mut self, model: impl Into<String>) -> Self {
        self.default_model = Some(model.into());
        self
    }

    /// Sets the number of dimensions for a request without one.
    #[must_use]
    pub fn default_dimensions(mut self, dimensions: usize) -> Self {
        self.default_dimensions = Some(dimensions);
        self
    }
}

impl<T: EmbeddingClient + ?Sized> EmbeddingClient for Arc<T> {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        (**self).embed(inputs, options)
    }

    fn info(&self) -> EmbeddingClientInfo {
        (**self).info()
    }
}

/// What a caller can give to an embedding client: a text, a content, or a list of them.
pub trait IntoInputs {
    /// The inputs as contents.
    fn into_inputs(self) -> Vec<Content>;
}

impl IntoInputs for &str {
    fn into_inputs(self) -> Vec<Content> {
        vec![Content::text(self)]
    }
}

impl IntoInputs for String {
    fn into_inputs(self) -> Vec<Content> {
        vec![Content::text(self)]
    }
}

impl IntoInputs for Content {
    fn into_inputs(self) -> Vec<Content> {
        vec![self]
    }
}

impl<T: IntoInputs> IntoInputs for Vec<T> {
    fn into_inputs(self) -> Vec<Content> {
        self.into_iter().flat_map(T::into_inputs).collect()
    }
}

impl<T: IntoInputs, const N: usize> IntoInputs for [T; N] {
    fn into_inputs(self) -> Vec<Content> {
        self.into_iter().flat_map(T::into_inputs).collect()
    }
}

/// Short ways to use an embedding client.
pub trait EmbeddingClientExt: EmbeddingClient {
    /// Embeds one input.
    fn embed_one(
        &self,
        input: impl IntoInputs + Send,
        options: &EmbeddingOptions,
    ) -> impl Future<Output = Result<Embedding>> + Send {
        async move {
            let inputs = input.into_inputs();
            let embeddings = self.embed(&inputs, options).await?;
            let count = embeddings.len();
            let mut items = embeddings.into_iter();
            match (items.next(), items.next()) {
                (Some(only), None) => Ok(only),
                _ => Err(Error::new(
                    ErrorKind::IntegrationInvalidResponse,
                    format!(
                        "Expected exactly one embedding to be generated, but received {count}."
                    ),
                )),
            }
        }
    }

    /// Embeds one input and gives only the vector.
    fn embed_vector(
        &self,
        input: impl IntoInputs + Send,
        options: &EmbeddingOptions,
    ) -> impl Future<Output = Result<Vector>> + Send {
        async move { Ok(self.embed_one(input, options).await?.vector) }
    }

    /// Embeds inputs and gives each one together with its embedding.
    fn embed_pairs(
        &self,
        inputs: impl IntoInputs + Send,
        options: &EmbeddingOptions,
    ) -> impl Future<Output = Result<Vec<(Content, Embedding)>>> + Send {
        async move {
            let inputs = inputs.into_inputs();
            if inputs.is_empty() {
                return Ok(Vec::new());
            }
            let embeddings = self.embed(&inputs, options).await?;
            if embeddings.len() != inputs.len() {
                return Err(Error::new(
                    ErrorKind::IntegrationInvalidResponse,
                    format!(
                        "Expected the number of embeddings ({}) to match the number of inputs ({}).",
                        embeddings.len(),
                        inputs.len()
                    ),
                ));
            }
            Ok(inputs.into_iter().zip(embeddings).collect())
        }
    }
}

impl<T: EmbeddingClient + ?Sized> EmbeddingClientExt for T {}
