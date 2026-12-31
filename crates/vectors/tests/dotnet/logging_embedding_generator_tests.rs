use agent_framework_testkit::Recorder;
use agent_framework_vectors::embedding::{EmbeddingClientExt, EmbeddingLayers, EmbeddingOptions};
use tracing::Level;

use crate::support::embedder::Embedder;

/// .NET shows the inputs at the level trace. Here this also needs the switch for private data.
#[tokio::test]
async fn get_response_async_logs_response_invocation_and_completion() {
    for is_sensitive in [false, true] {
        let recording = Recorder::start();
        let switch = if is_sensitive { "true" } else { "false" };
        let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", switch)]);
        let client = Embedder::same([1.0, 2.0, 3.0]).layers();
        let client = client.logged_with(telemetry.unwrap()).build();
        let options = EmbeddingOptions::new();
        client.embed_one("Blue whale", &options).await.unwrap();

        let lines = recording.lines();
        let [start, end] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert_eq!(start.message, "Request for embeddings: started.");
        assert_eq!(end.message, "Request for embeddings: completed.");
        assert_eq!(end.fields["count"], 1);
        assert_eq!(end.level, Level::DEBUG);
        let level = if is_sensitive {
            Level::TRACE
        } else {
            Level::DEBUG
        };
        assert_eq!(start.level, level);
        assert_eq!(format!("{start:?}").contains("Blue whale"), is_sensitive);
        assert!(!format!("{end:?}").contains("Blue whale"));
    }
}
