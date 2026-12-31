//! Embeddings in a store that several programs share.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::{BoxFuture, CacheStore};
use agent_framework_types::{Content, Error, ErrorKind, Result};
use agent_framework_vectors::Vector;
use agent_framework_vectors::embedding::{
    Embedding, EmbeddingClient, EmbeddingClientInfo, EmbeddingLayers as _, EmbeddingOptions,
    Embeddings, SharedCache,
};

#[derive(Default)]
struct Store {
    entries: Mutex<HashMap<String, Vec<u8>>>,
    is_broken: bool,
}

impl Store {
    fn check(&self) -> Result<()> {
        if self.is_broken {
            return Err(Error::new(ErrorKind::Integration, "no connection"));
        }
        Ok(())
    }
}

impl CacheStore for Store {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>>> {
        let found = self.entries.lock().unwrap().get(key).cloned();
        Box::pin(async move { self.check().map(|()| found) })
    }

    fn set<'a>(&'a self, key: &'a str, value: Vec<u8>) -> BoxFuture<'a, Result<()>> {
        self.entries.lock().unwrap().insert(key.to_owned(), value);
        Box::pin(async move { self.check() })
    }
}

/// Counts the texts that it gets.
#[derive(Default)]
struct Lengths(AtomicUsize);

impl EmbeddingClient for Lengths {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        self.0.fetch_add(inputs.len(), Ordering::Relaxed);
        let vectors = inputs.iter().map(|input| {
            #[expect(clippy::cast_precision_loss, reason = "the texts are short")]
            let length = input.as_text().unwrap_or_default().len() as f32;
            Embedding::new(Vector::F32(vec![length, 0.1]))
        });
        let vectors = vectors.collect();
        Box::pin(async { Ok(vectors) })
    }

    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::new("test")
    }
}

/// Asks two times, each time with a new client, as two programs do. Gives the vectors and the number of texts that were paid.
async fn ask_twice(store: &Arc<Store>) -> (Embeddings, usize) {
    let lengths = Arc::new(Lengths::default());
    let mut last = Embeddings::default();
    for _ in 0..2 {
        let client = Arc::clone(&lengths).layers();
        let client = client.cached(SharedCache::new(Arc::clone(store))).build();
        let inputs = [Content::text("one"), Content::text("three")];
        last = client
            .embed(&inputs, &EmbeddingOptions::new())
            .await
            .unwrap();
    }
    (last, lengths.0.load(Ordering::Relaxed))
}

fn assert_right(found: &Embeddings) {
    let vectors: Vec<_> = found.iter().map(|it| it.vector.to_f32().unwrap()).collect();
    assert_eq!(vectors, [[3.0, 0.1], [5.0, 0.1]]);
}

#[tokio::test]
async fn two_programs_share_embeddings() {
    let store = Arc::new(Store::default());
    let (found, paid) = ask_twice(&store).await;
    assert_right(&found);
    assert_eq!(paid, 2);
    // No key shows a text.
    let entries = store.entries.lock().unwrap();
    assert!(
        entries.keys().all(|key| key.len() == 64),
        "{:?}",
        entries.keys()
    );
}

#[tokio::test]
async fn a_store_that_fails_is_no_error() {
    let store = Arc::new(Store {
        is_broken: true,
        ..Store::default()
    });
    let (found, paid) = ask_twice(&store).await;
    assert_right(&found);
    assert_eq!(paid, 4);
}

#[tokio::test]
async fn an_entry_that_nobody_can_read_is_made_again() {
    let store = Arc::new(Store::default());
    ask_twice(&store).await;
    for entry in store.entries.lock().unwrap().values_mut() {
        entry.truncate(5);
    }
    let (found, paid) = ask_twice(&store).await;
    assert_right(&found);
    assert_eq!(paid, 2);
}
