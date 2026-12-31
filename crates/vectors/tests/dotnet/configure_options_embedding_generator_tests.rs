use std::sync::{Arc, Mutex};

use agent_framework_vectors::embedding::{
    EmbeddingClient, EmbeddingClientExt, EmbeddingOptions, Embeddings,
};

use crate::support::embedder::Embedder;

#[tokio::test]
async fn configure_options_returned_instance_passed_to_next_client() {
    for provided in [
        EmbeddingOptions::new(),
        EmbeddingOptions::new().model("test"),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        let client = Embedder::new(move |_, options| {
            kept.lock().unwrap().push(options);
            async { Ok(Embeddings::default()) }
        });
        let expected = provided.clone();
        let client = client
            .layers()
            .configure(move |options| {
                assert_eq!(*options, expected);
                options.dimensions = Some(7);
            })
            .build();
        client.embed(&[], &provided).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), [provided.clone().dimensions(7)]);
        // The caller keeps its own options.
        assert_eq!(provided.dimensions, None);
    }
}
