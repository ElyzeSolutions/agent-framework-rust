//! An embedding client that asks a function of the test.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::BoxFuture;
use agent_framework_types::{Content, Result};
use agent_framework_vectors::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};

type Answer =
    dyn Fn(Vec<String>, EmbeddingOptions) -> BoxFuture<'static, Result<Embeddings>> + Send + Sync;

#[derive(Clone)]
pub struct Embedder {
    answer: Arc<Answer>,
    calls: Arc<AtomicUsize>,
    info: EmbeddingClientInfo,
}

impl Embedder {
    pub fn new<F, B>(answer: F) -> Self
    where
        F: Fn(Vec<String>, EmbeddingOptions) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Embeddings>> + Send + 'static,
    {
        Self {
            answer: Arc::new(move |texts, options| Box::pin(answer(texts, options))),
            calls: Arc::default(),
            info: EmbeddingClientInfo::default(),
        }
    }

    /// The same vector for each text.
    pub fn same(vector: [f32; 3]) -> Self {
        Self::new(move |texts, _| async move { Ok(texts.iter().map(|_| vector).collect()) })
    }

    pub fn with_info(mut self, info: EmbeddingClientInfo) -> Self {
        self.info = info;
        self
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let texts = inputs.iter().filter_map(Content::as_text);
        (self.answer)(texts.map(str::to_owned).collect(), options.clone())
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.info.clone()
    }
}
