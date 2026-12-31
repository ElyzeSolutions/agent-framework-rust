use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_framework_types::{Content, Error, ErrorKind};
use agent_framework_vectors::embedding::{
    Embedding, EmbeddingClient, EmbeddingClientExt, EmbeddingLayers, EmbeddingOptions, Embeddings,
    MemoryCache,
};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::support::embedder::Embedder;

const LIMIT: Duration = Duration::from_secs(10);

/// An embedding with all its values.
fn full(number: usize) -> Embedding {
    let mut embedding = Embedding::new([1.0_f32, 2.0, 3.0]).model(format!("someModel{number}"));
    embedding.created_at = Some(format!("2024-08-01T{number:02}:00:00Z"));
    let properties = &mut embedding.additional_properties;
    properties.insert(format!("a{number}"), json!(format!("b{number}")));
    embedding
}

fn cached(client: &Embedder) -> Arc<dyn EmbeddingClient> {
    client
        .clone()
        .layers()
        .cached(MemoryCache::new(100))
        .build()
}

fn texts(numbers: impl IntoIterator<Item = usize>) -> Vec<Content> {
    let numbers = numbers.into_iter();
    numbers
        .map(|number| Content::text(number.to_string()))
        .collect()
}

#[tokio::test]
async fn caches_success_results_async() {
    let inner = Embedder::new(|_, _| async { Ok([full(1)].into_iter().collect()) });
    let client = cached(&inner);
    let options = EmbeddingOptions::new();
    for _ in 0..2 {
        let embedding = client.embed_one("abc", &options).await.unwrap();
        assert_eq!(embedding, full(1));
        assert_eq!(inner.calls(), 1);
    }
    client.embed_one("def", &options).await.unwrap();
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn supports_partially_cached_batches_async() {
    let inner = Embedder::new(|texts, _| async move {
        assert!(texts.len() == 4 || texts.len() == 6, "{texts:?}");
        let numbers = texts.iter().map(|text| full(text.parse().unwrap()));
        Ok(numbers.collect())
    });
    let client = cached(&inner);
    let options = EmbeddingOptions::new();
    let some = client.embed(&texts([0, 4, 5, 8]), &options).await.unwrap();
    assert_eq!(some.items, [0, 4, 5, 8].map(full));
    for _ in 0..2 {
        let all = client.embed(&texts(0..10), &options).await.unwrap();
        assert_eq!(all.items, (0..10).map(full).collect::<Vec<_>>());
        assert_eq!(inner.calls(), 2);
    }
}

#[tokio::test]
async fn allows_concurrent_calls_async() {
    let inner = Embedder::new(|_, _| async {
        tokio::task::yield_now().await;
        Ok([full(1)].into_iter().collect())
    });
    let client = cached(&inner);
    let options = EmbeddingOptions::new();
    let ask = || client.embed_one("abc", &options);
    let (first, second) = tokio::join!(ask(), ask());
    assert_eq!(first.unwrap(), full(1));
    assert_eq!(second.unwrap(), full(1));
    assert_eq!(inner.calls(), 2);
    assert_eq!(ask().await.unwrap(), full(1));
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn does_not_cache_exception_results_async() {
    let inner = Embedder::new(|_, _| async { Err(Error::new(ErrorKind::Other, "some failure")) });
    let client = cached(&inner);
    for calls in 1..3 {
        let error = client.embed_one("abc", &EmbeddingOptions::new()).await;
        assert_eq!(error.unwrap_err().message(), "some failure");
        assert_eq!(inner.calls(), calls);
    }
}

#[tokio::test]
async fn does_not_cache_canceled_results_async() {
    let is_first = AtomicBool::new(true);
    let inner = Embedder::new(move |_, _| {
        let is_first = is_first.swap(false, Ordering::SeqCst);
        async move {
            if is_first {
                std::future::pending::<()>().await;
            }
            Ok([full(1)].into_iter().collect())
        }
    });
    let client = cached(&inner);
    let options = EmbeddingOptions::new();
    // The caller stops to wait.
    let first = client.embed_one("abc", &options);
    assert!(timeout(Duration::from_millis(5), first).await.is_err());
    assert_eq!(inner.calls(), 1);
    let second = timeout(LIMIT, client.embed_one("abc", &options)).await;
    assert_eq!(second.unwrap().unwrap(), full(1));
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn cache_key_varies_by_embedding_options_async() {
    let inner = Embedder::new(|_, options| async move {
        let text = options.additional_properties["someKey"].to_string();
        let vector: Vec<f32> = text.bytes().map(f32::from).collect();
        Ok([Embedding::new(vector)].into_iter().collect())
    });
    let client = cached(&inner);
    let ask = |value: &str| {
        let options = EmbeddingOptions::new().with("someKey", value);
        let client = &client;
        async move { client.embed_vector("abc", &options).await.unwrap() }
    };
    let first = ask("value 1").await;
    assert_eq!(ask("value 1").await, first);
    assert_eq!(inner.calls(), 1);
    assert_ne!(ask("value 2").await, first);
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn cache_key_varies_by_additional_key_values_async() {
    let inner = Embedder::same([1.0, 2.0, 3.0]);
    let cache = Arc::new(MemoryCache::new(100));
    let with = |values: Vec<Value>| {
        let layers = inner.clone().layers();
        layers.cached_with(Arc::clone(&cache), values).build()
    };
    let cases = [
        (vec![], 1),
        (vec![], 1),
        (vec![json!("extraKey")], 2),
        (vec![json!("extraKey")], 2),
        (vec![], 2),
    ];
    for (values, calls) in cases {
        let client = with(values);
        let options = EmbeddingOptions::new();
        client.embed_one("abc", &options).await.unwrap();
        assert_eq!(inner.calls(), calls);
    }
    assert_eq!(cache.len(), 2);
    let nothing = with(vec![]).embed(&[], &EmbeddingOptions::new()).await;
    assert_eq!(nothing.unwrap(), Embeddings::default());
    assert_eq!(inner.calls(), 2);
}
