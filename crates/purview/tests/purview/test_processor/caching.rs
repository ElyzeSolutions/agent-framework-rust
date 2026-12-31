mod test_scoped_content_processor_caching {
    use std::sync::Arc;

    use agent_framework_core::types::Message;
    use agent_framework_purview::{MemoryCache, PurviewFailure};
    use http::StatusCode;

    use crate::support::{Answers, Graph, SCOPES, USER, person, settings, status, upload, warm};

    #[tokio::test]
    async fn test_protection_scopes_cached_on_first_call() {
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings());
        warm(&processor).await;
        assert_eq!(graph.count(SCOPES), 1);
        warm(&processor).await;
        assert_eq!(graph.count(SCOPES), 1);
    }

    #[tokio::test]
    async fn test_payment_required_exception_cached_at_tenant_level() {
        let graph = Graph::new(Answers {
            scopes: status(StatusCode::PAYMENT_REQUIRED),
            ..Answers::default()
        });
        let processor = graph.processor(&person(USER), settings());
        warm(&processor).await;
        let error = upload(&processor, &[Message::user("Test")])
            .await
            .unwrap_err();
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
        assert_eq!(graph.count(SCOPES), 1);
    }

    #[tokio::test]
    async fn test_custom_cache_provider_used() {
        let cache = Arc::new(MemoryCache::new(1000));
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings());
        warm(&processor.with_cache(Arc::clone(&cache))).await;
        assert_ne!(cache.bytes(), 0);
    }
}
