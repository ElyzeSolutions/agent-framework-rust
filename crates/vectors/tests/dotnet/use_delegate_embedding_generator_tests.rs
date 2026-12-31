use agent_framework_types::Content;
use agent_framework_vectors::embedding::{
    Embedding, EmbeddingClient, EmbeddingClientExt, EmbeddingOptions, Embeddings,
};

use crate::support::embedder::Embedder;

tokio::task_local! {
    static NUMBER: u8;
}

#[tokio::test]
async fn generate_func_context_propagated() {
    let options = EmbeddingOptions::new().model("test");
    let expected = options.clone();
    let inner = Embedder::new(move |texts, options| {
        assert_eq!(texts, ["hello"]);
        assert_eq!(options, expected);
        async {
            assert_eq!(NUMBER.get(), 42);
            Ok(Embeddings::default())
        }
    });
    let client = inner
        .clone()
        .layers()
        .wrap_fn(|inputs, options, next| {
            Box::pin(async move {
                let mut embeddings = NUMBER.scope(42, next.embed(inputs, options)).await?;
                embeddings.items.push(Embedding::new([1.0_f32]));
                Ok(embeddings)
            })
        })
        .build();
    let inputs = [Content::text("hello")];
    let embeddings = client.embed(&inputs, &options).await.unwrap();
    assert_eq!(embeddings.len(), 1);
    assert_eq!(inner.calls(), 1);
}
