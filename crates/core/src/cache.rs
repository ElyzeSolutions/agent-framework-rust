//! A place that keeps answers and embeddings for the next request.

use std::sync::Arc;

use agent_framework_types::Result;

use crate::BoxFuture;

/// Keeps bytes under a key, in the memory of the program or in a service that several programs share.
///
/// The cache of answers and the cache of embeddings both use it, so one implementation for your service is enough. A key is a hash
/// and shows no text, but the value is the text of the answer: protect the service as you protect the conversations. The store
/// decides how long it keeps an entry.
pub trait CacheStore: Send + Sync {
    /// The bytes with this key.
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>>>;

    /// Keeps bytes. They take the place of older ones with the same key.
    fn set<'a>(&'a self, key: &'a str, value: Vec<u8>) -> BoxFuture<'a, Result<()>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: CacheStore + ?Sized> CacheStore for Arc<T> {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>>> {
        (**self).get(key)
    }

    fn set<'a>(&'a self, key: &'a str, value: Vec<u8>) -> BoxFuture<'a, Result<()>> {
        (**self).set(key, value)
    }
}
