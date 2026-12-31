//! Keeps embeddings in the store that the cache of answers uses too.

use agent_framework_core::{BoxFuture, CacheStore};
use agent_framework_types::{Error, Result};
use tracing::warn;

use super::{Embedding, EmbeddingCache};

/// Keeps embeddings in a [`CacheStore`], for example in a service that several programs share.
///
/// A store that fails costs one more request and is no error: the client makes the embedding again. The log has only the kind of the
/// error. The same is true for an entry that nobody can read.
///
/// ```
/// # use agent_framework_core::CacheStore;
/// # use agent_framework_vectors::embedding::{EmbeddingClient, EmbeddingLayers, SharedCache};
/// # fn build(client: impl EmbeddingClient + 'static, store: impl CacheStore + 'static) {
/// let client = client.layers().cached(SharedCache::new(store)).build();
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct SharedCache<S>(S);

impl<S: CacheStore> SharedCache<S> {
    /// Keeps embeddings in this store.
    pub fn new(store: S) -> Self {
        Self(store)
    }
}

impl<S: CacheStore> EmbeddingCache for SharedCache<S> {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Embedding>>> {
        Box::pin(async move {
            let found = self.0.get(key).await;
            let found = found
                .and_then(|bytes| Ok(bytes.map(|it| serde_json::from_slice(&it)).transpose()?));
            Ok(found.unwrap_or_else(|error| {
                failed(&error);
                None
            }))
        })
    }

    fn set<'a>(&'a self, key: &'a str, embedding: &'a Embedding) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let bytes = serde_json::to_vec(embedding)?;
            if let Err(error) = self.0.set(key, bytes).await {
                failed(&error);
            }
            Ok(())
        })
    }
}

fn failed(error: &Error) {
    warn!(kind = ?error.kind(), "The cache of embeddings failed.");
}
