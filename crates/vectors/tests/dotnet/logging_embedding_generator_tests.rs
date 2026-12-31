use agent_framework_vectors::embedding::{EmbeddingClientExt, EmbeddingLayers, EmbeddingOptions};
use tracing::Level;

use crate::support::embedder::Embedder;
use crate::support::logs::Logs;

#[tokio::test]
async fn get_response_async_logs_response_invocation_and_completion() {
    for level in [Level::TRACE, Level::DEBUG, Level::INFO] {
        let (logs, _guard) = Logs::start(level);
        let client = Embedder::same([1.0, 2.0, 3.0]).layers().logged().build();
        let options = EmbeddingOptions::new();
        client.embed_one("Blue whale", &options).await.unwrap();
        let events = logs.events();
        if level == Level::INFO {
            assert_eq!(events.len(), 0);
            continue;
        }
        let [start, end] = &events[..] else {
            panic!("{events:?}");
        };
        assert!(start.get("message").contains("starts"), "{start:?}");
        let has_text = start.get("inputs").contains("Blue whale");
        assert_eq!(has_text, level == Level::TRACE);
        assert_eq!(format!("{events:?}").contains("Blue whale"), has_text);
        assert_eq!(end.get("count"), "1");
    }
}
