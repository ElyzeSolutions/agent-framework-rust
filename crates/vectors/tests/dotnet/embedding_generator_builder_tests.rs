use std::sync::{Arc, Mutex};

use agent_framework_vectors::embedding::{
    EmbeddingClient, EmbeddingClientExt, EmbeddingLayers, EmbeddingOptions,
};

use crate::support::embedder::Embedder;

#[tokio::test]
async fn builds_pipeline_in_order_added() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let named = |name: &'static str| {
        let order = Arc::clone(&order);
        move |next: Arc<dyn EmbeddingClient>| {
            Embedder::new(move |texts, options| {
                order.lock().unwrap().push(name);
                let next = Arc::clone(&next);
                async move {
                    let inputs = texts.iter().map(agent_framework_types::Content::text);
                    next.embed(&inputs.collect::<Vec<_>>(), &options).await
                }
            })
        }
    };
    let inner = Embedder::same([1.0, 2.0, 3.0]);
    let client = inner
        .clone()
        .layers()
        .wrap(named("First"))
        .wrap(named("Second"))
        .wrap(named("Third"))
        .build();
    let vector = client.embed_vector("text", &EmbeddingOptions::new()).await;
    assert_eq!(vector.unwrap(), [1.0_f32, 2.0, 3.0].into());
    assert_eq!(*order.lock().unwrap(), ["First", "Second", "Third"]);
    assert_eq!(inner.calls(), 1);
}
