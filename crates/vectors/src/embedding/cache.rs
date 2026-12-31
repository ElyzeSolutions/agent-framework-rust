//! Keeps embeddings, so that the same text is not paid twice.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_types::{Content, Error, ErrorKind, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Embedding, EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings};
use crate::json::canonical;

/// A place for embeddings. A key is a hash: it does not show the text.
pub trait EmbeddingCache: Send + Sync {
    /// The embedding with this key.
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Embedding>>>;

    /// Keeps an embedding.
    fn set<'a>(&'a self, key: &'a str, embedding: &'a Embedding) -> BoxFuture<'a, Result<()>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: EmbeddingCache + ?Sized> EmbeddingCache for Arc<T> {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Embedding>>> {
        (**self).get(key)
    }

    fn set<'a>(&'a self, key: &'a str, embedding: &'a Embedding) -> BoxFuture<'a, Result<()>> {
        (**self).set(key, embedding)
    }
}

/// A cache in the memory of the program. When it is full, the oldest entry goes.
pub struct MemoryCache {
    limit: usize,
    entries: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    by_key: HashMap<String, Embedding>,
    /// The keys, the oldest one first.
    order: VecDeque<String>,
}

impl MemoryCache {
    /// A cache with room for this number of embeddings.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Mutex::default(),
        }
    }

    /// The number of embeddings that it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().by_key.len()
    }

    /// True without embeddings.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Entries> {
        // A panic of another thread cannot leave half of an entry here.
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EmbeddingCache for MemoryCache {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Embedding>>> {
        let found = self.lock().by_key.get(key).cloned();
        Box::pin(std::future::ready(Ok(found)))
    }

    fn set<'a>(&'a self, key: &'a str, embedding: &'a Embedding) -> BoxFuture<'a, Result<()>> {
        let mut entries = self.lock();
        let old = entries.by_key.insert(key.to_owned(), embedding.clone());
        if old.is_none() {
            entries.order.push_back(key.to_owned());
        }
        while entries.order.len() > self.limit {
            if let Some(oldest) = entries.order.pop_front() {
                entries.by_key.remove(&oldest);
            }
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

pub(super) struct Cached<C> {
    next: Arc<dyn EmbeddingClient>,
    cache: C,
    key_values: Vec<Value>,
}

impl<C: EmbeddingCache> Cached<C> {
    pub(super) fn new(next: Arc<dyn EmbeddingClient>, cache: C, key_values: Vec<Value>) -> Self {
        Self {
            next,
            cache,
            key_values,
        }
    }

    /// All that changes the vector is in the key: the input, the options, and the model that the client uses without options.
    fn key(&self, input: &Content, options: &Value, info: &Value) -> Result<String> {
        let parts = json!([serde_json::to_value(input)?, options, info, self.key_values]);
        let hash = Sha256::digest(canonical(&parts));
        Ok(hash
            .iter()
            .fold(String::with_capacity(64), |mut key, byte| {
                // Writing to a `String` cannot fail.
                let _ = write!(key, "{byte:02x}");
                key
            }))
    }

    async fn embed(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        if inputs.is_empty() {
            return Ok(Embeddings::default());
        }
        let info = self.next.info();
        let info = json!([
            info.provider,
            info.url,
            info.default_model,
            info.default_dimensions
        ]);
        let options_json = serde_json::to_value(options)?;
        let mut found = Vec::with_capacity(inputs.len());
        let mut missing_inputs = Vec::new();
        let mut missing_keys = Vec::new();
        for input in inputs {
            let key = self.key(input, &options_json, &info)?;
            let known = self.cache.get(&key).await?;
            if known.is_none() {
                missing_inputs.push(input.clone());
                missing_keys.push(key);
            }
            found.push(known);
        }
        if missing_inputs.is_empty() {
            return Ok(found.into_iter().flatten().collect());
        }
        let mut answer = self.next.embed(&missing_inputs, options).await?;
        if answer.len() != missing_inputs.len() {
            return Err(Error::new(
                ErrorKind::IntegrationInvalidResponse,
                format!(
                    "Expected {} embeddings to be generated, but received {}.",
                    missing_inputs.len(),
                    answer.len()
                ),
            ));
        }
        for (key, embedding) in missing_keys.iter().zip(&answer) {
            self.cache.set(key, embedding).await?;
        }
        let mut new = std::mem::take(&mut answer.items).into_iter();
        let all = found.into_iter().map(|known| known.or_else(|| new.next()));
        answer.items = all.flatten().collect();
        Ok(answer)
    }
}

impl<C: EmbeddingCache> EmbeddingClient for Cached<C> {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.embed(inputs, options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}
