//! An embedding client that asks a function of the test.

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Result};

type Answer = dyn Fn(Vec<String>) -> Result<Embeddings> + Send + Sync;

pub struct Embedder(Box<Answer>);

impl Embedder {
    pub fn new(answer: impl Fn(Vec<String>) -> Result<Embeddings> + Send + Sync + 'static) -> Self {
        Self(Box::new(answer))
    }

    /// The same vector for each text.
    pub fn same(vector: [f32; 3]) -> Self {
        Self::new(move |texts| Ok(texts.iter().map(|_| vector).collect()))
    }
}

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let texts = inputs.iter().filter_map(Content::as_text);
        let answer = (self.0)(texts.map(str::to_owned).collect());
        Box::pin(std::future::ready(answer))
    }
}
