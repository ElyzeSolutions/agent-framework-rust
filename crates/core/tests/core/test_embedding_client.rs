//! `test_embedding_client.py`.

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::Vector;
use agent_framework_core::embedding::{Embedding, EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Result, UsageDetails};

fn texts<const N: usize>(texts: [&str; N]) -> [Content; N] {
    texts.map(Content::text)
}

struct MockClient;

impl EmbeddingClient for MockClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(async move {
            let one = || Embedding::new([0.1_f32, 0.2, 0.3]).model("mock-model");
            let items: Embeddings = inputs.iter().map(|_| one()).collect();
            let mut usage = UsageDetails::new();
            usage.set("prompt_tokens", i64::try_from(inputs.len()).unwrap());
            Ok(items.with_usage(usage))
        })
    }
}

#[tokio::test]
async fn test_base_get_embeddings() {
    let result = MockClient
        .embed(&texts(["hello", "world"]), &EmbeddingOptions::new())
        .await
        .unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].vector, Vector::from([0.1_f32, 0.2, 0.3]));
    assert_eq!(result[0].model.as_deref(), Some("mock-model"));
}

#[tokio::test]
async fn test_base_get_embeddings_with_options() {
    let options = EmbeddingOptions::new().model("test").dimensions(3);
    let result = MockClient.embed(&texts(["hello"]), &options).await;
    assert_eq!(result.unwrap().len(), 1);
}

#[tokio::test]
async fn test_base_get_embeddings_usage() {
    let inputs = texts(["a", "b", "c"]);
    let result = MockClient.embed(&inputs, &EmbeddingOptions::new()).await;
    let usage = result.unwrap().usage.unwrap();
    assert_eq!(usage.get("prompt_tokens"), Some(3));
}
