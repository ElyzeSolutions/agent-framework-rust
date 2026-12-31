//! What a run gets.

mod test_before_run {
    use agent_framework_core::types::{ErrorKind, Message};
    use agent_framework_mem0::{Mem0Provider, MemoryScope};
    use agent_framework_testkit::{FakeTransport, HttpReply, Logs};
    use serde_json::{Value, json};

    use crate::support::{added, before, platform, self_hosted};

    fn one_user(provider: Mem0Provider) -> Mem0Provider {
        let user = MemoryScope::user("u1");
        provider.store_for(user.clone()).search_for(user)
    }

    fn service(answer: &Value) -> FakeTransport {
        FakeTransport::new().otherwise(HttpReply::json(answer))
    }

    #[tokio::test]
    async fn test_memories_added_to_context() {
        let service = service(
            &json!([{"memory": "User likes Python"}, {"memory": "User prefers dark mode"}]),
        );
        let provider = one_user(platform(&service));
        let turn = before(&provider, vec![Message::user("Hello")])
            .await
            .unwrap();
        assert_eq!(service.sent().len(), 1);
        let expected = format!(
            "{}\nUser likes Python\nUser prefers dark mode",
            provider.context_prompt()
        );
        assert_eq!(added(&turn, "mem0"), [expected]);
    }

    #[tokio::test]
    async fn test_empty_input_skips_search() {
        let service = service(&json!([]));
        let turn = before(&one_user(platform(&service)), vec![Message::user("")])
            .await
            .unwrap();
        assert!(service.sent().is_empty());
        assert_eq!(turn.context(), []);
    }

    #[tokio::test]
    async fn test_empty_search_results_no_messages() {
        let provider = one_user(platform(&service(&json!([]))));
        let turn = before(&provider, vec![Message::user("test")])
            .await
            .unwrap();
        assert_eq!(turn.context(), []);
    }

    #[tokio::test]
    async fn test_validates_filters_before_search() {
        let service = FakeTransport::new();
        let error = before(&platform(&service), vec![Message::user("test")])
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("At least one of the filters"));
        assert!(service.sent().is_empty());
    }

    #[tokio::test]
    async fn test_v1_1_response_format() {
        let service = service(&json!({"results": [{"memory": "remembered fact"}]}));
        let turn = before(&one_user(platform(&service)), vec![Message::user("test")])
            .await
            .unwrap();
        assert!(added(&turn, "mem0")[0].contains("remembered fact"));
    }

    #[tokio::test]
    async fn test_search_query_combines_input_messages() {
        let service = service(&json!([]));
        let input = vec![Message::user("Hello"), Message::user("World")];
        before(&one_user(platform(&service)), input).await.unwrap();
        assert_eq!(service.bodies()[0]["query"], "Hello\nWorld");
    }

    #[tokio::test]
    async fn test_oss_client_passes_filters_dict() {
        let service = service(&json!([{"memory": "User likes Python"}]));
        before(
            &one_user(self_hosted(&service)),
            vec![Message::user("Hello")],
        )
        .await
        .unwrap();
        assert_eq!(service.paths(), ["POST search"]);
        let expected = json!({"query": "Hello", "filters": {"user_id": "u1"}});
        assert_eq!(service.bodies(), [expected]);
    }

    #[tokio::test]
    async fn test_oss_client_rejects_application_id_with_user_or_agent() {
        let service = service(&json!([]));
        let search = MemoryScope::user("u1").with_agent("a1");
        let provider = self_hosted(&service)
            .store_for(search.clone().with_application("app1"))
            .search_for(search);
        let error = before(&provider, vec![Message::user("hello")])
            .await
            .err()
            .unwrap();
        assert!(error.message().contains("application_id is not supported"));
        assert!(service.sent().is_empty());
    }

    #[tokio::test]
    async fn test_oss_client_rejects_application_id_only() {
        let service = service(&json!([]));
        let application = MemoryScope::new().with_application("app1");
        let provider = self_hosted(&service)
            .store_for(application.clone())
            .search_for(application);
        let error = before(&provider, vec![Message::user("Hello")])
            .await
            .err()
            .unwrap();
        assert!(error.message().contains("application_id is not supported"));
        assert!(service.sent().is_empty());
    }

    #[tokio::test]
    async fn test_platform_client_passes_filters_dict_except_app_id() {
        let service = service(&json!([]));
        let scope = MemoryScope::user("u1").with_agent("a1");
        let provider = platform(&service)
            .store_for(scope.clone())
            .search_for(scope);
        before(&provider, vec![Message::user("hello")])
            .await
            .unwrap();
        let bodies = service.bodies();
        assert_eq!(bodies.len(), 2);
        for filters in [json!({"user_id": "u1"}), json!({"agent_id": "a1"})] {
            assert!(bodies.contains(&json!({"query": "hello", "filters": filters})));
        }
    }

    #[tokio::test]
    async fn test_platform_client_keeps_app_id() {
        let service = service(&json!([]));
        let scope = MemoryScope::user("u1").with_application("app1");
        let provider = platform(&service)
            .store_for(scope.clone())
            .search_for(scope);
        before(&provider, vec![Message::user("Hello")])
            .await
            .unwrap();
        let expected = json!({"query": "Hello", "filters": {"user_id": "u1", "app_id": "app1"}});
        assert_eq!(service.bodies(), [expected]);
    }

    #[tokio::test]
    async fn test_no_search_scope_skips_retrieval() {
        let logs = Logs::start();
        let service = service(&json!([]));
        let scope = MemoryScope::user("u1")
            .with_agent("a1")
            .with_application("app1");
        let provider = platform(&service).store_for(scope);
        for _ in 0..2 {
            let turn = before(&provider, vec![Message::user("Hello")])
                .await
                .unwrap();
            assert_eq!(turn.context(), []);
        }
        assert!(service.sent().is_empty());
        assert_eq!(logs.warnings().len(), 1);
    }

    #[tokio::test]
    async fn test_search_scope_does_not_inherit_storage_scope() {
        let service = service(&json!([]));
        let provider = platform(&service)
            .store_for(MemoryScope::user("u1").with_agent("shared-agent"))
            .search_for(MemoryScope::user("u1"));
        before(&provider, vec![Message::user("Hello")])
            .await
            .unwrap();
        let expected = json!({"query": "Hello", "filters": {"user_id": "u1"}});
        assert_eq!(service.bodies(), [expected]);
    }

    #[tokio::test]
    async fn test_search_agent_id_opts_into_agent_partition() {
        let service = service(&json!([]));
        let provider = platform(&service)
            .store_for(MemoryScope::user("u1").with_agent("storage-agent"))
            .search_for(MemoryScope::new().with_agent("shared-knowledge"));
        before(&provider, vec![Message::user("Hello")])
            .await
            .unwrap();
        let expected = json!({"query": "Hello", "filters": {"agent_id": "shared-knowledge"}});
        assert_eq!(service.bodies(), [expected]);
    }
}
