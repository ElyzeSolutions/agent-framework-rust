use agent_framework_types::ErrorKind;
use agent_framework_vectors::Vector;
use agent_framework_vectors::embedding::{EmbeddingClientExt, EmbeddingOptions};

use crate::support::embedder::Embedder;

#[tokio::test]
async fn generate_async_returns_single_embedding_async() {
    let client = Embedder::same([1.0, 2.0, 3.0]);
    let options = EmbeddingOptions::new();
    let expected = Vector::from([1.0_f32, 2.0, 3.0]);
    let embedding = client.embed_one("hello", &options).await.unwrap();
    assert_eq!(embedding.vector, expected);
    let vector = client.embed_vector("hello", &options).await.unwrap();
    assert_eq!(vector, expected);
}

#[tokio::test]
async fn generate_and_zip_embeddings_async_returns_expected_list() {
    let options = EmbeddingOptions::new();
    let client = Embedder::new(|texts, _| async move {
        let number = |text: &String| text.trim_start_matches("hello ").parse::<f32>().unwrap();
        Ok(texts.iter().map(|text| [number(text), 1.0]).collect())
    });
    for count in [0_u8, 1, 10] {
        let inputs: Vec<_> = (0..count).map(|number| format!("hello {number}")).collect();
        let pairs = client.embed_pairs(inputs.clone(), &options).await.unwrap();
        assert_eq!(pairs.len(), usize::from(count));
        for ((input, embedding), (number, text)) in pairs.iter().zip((0..count).zip(&inputs)) {
            assert_eq!(input.as_text(), Some(text.as_str()));
            assert_eq!(embedding.vector, [f32::from(number), 1.0].into());
        }
    }

    // A service that forgets one would give each text the vector of another one.
    let short = Embedder::new(|_, _| async { Ok([[1.0_f32]].into_iter().collect()) });
    let error = short.embed_pairs(["a", "b"], &options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}
