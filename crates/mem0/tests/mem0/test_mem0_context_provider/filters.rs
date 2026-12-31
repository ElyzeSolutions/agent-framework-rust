//! The check of the ids, and the body of a search.

mod test_validate_filters {
    use agent_framework_core::types::Result;
    use agent_framework_mem0::Mem0Service::{Platform, SelfHosted};
    use agent_framework_mem0::{Mem0Service, MemoryScope, MemoryScopes};

    fn check(service: Mem0Service, storage: MemoryScope) -> Result<()> {
        MemoryScopes::new(storage).check(service)
    }

    fn assert_no_application(result: Result<()>) {
        let error = result.unwrap_err();
        assert!(error.message().contains("application_id is not supported"));
    }

    #[test]
    fn test_raises_when_no_filters() {
        let error = check(Platform, MemoryScope::new()).unwrap_err();
        assert!(error.message().contains("At least one of the filters"));
    }

    #[test]
    fn test_passes_with_user_id() {
        check(Platform, MemoryScope::user("u1")).unwrap();
    }

    #[test]
    fn test_passes_with_agent_id() {
        check(Platform, MemoryScope::new().with_agent("a1")).unwrap();
    }

    #[test]
    fn test_passes_with_application_id() {
        check(Platform, MemoryScope::new().with_application("app1")).unwrap();
    }

    #[test]
    fn test_oss_application_id_only_raises() {
        assert_no_application(check(
            SelfHosted,
            MemoryScope::new().with_application("app1"),
        ));
    }

    #[test]
    fn test_oss_application_id_with_user_id_raises() {
        let scope = MemoryScope::user("u1").with_application("app1");
        assert_no_application(check(SelfHosted, scope));
    }

    #[test]
    fn test_oss_passes_with_user_id() {
        check(SelfHosted, MemoryScope::user("u1")).unwrap();
    }

    #[test]
    fn test_oss_search_application_id_raises() {
        let scopes = MemoryScopes::new(MemoryScope::user("u1"));
        let scopes = scopes.with_search(MemoryScope::new().with_application("app1"));
        assert_no_application(scopes.check(SelfHosted));
    }
}

mod test_build_search_kwargs {
    use agent_framework_core::Values;
    use agent_framework_core::telemetry::FreshProcess;
    use agent_framework_core::types::{JsonMap, Message};
    use agent_framework_mem0::{Mem0Client, Mem0Service, MemoryScope};
    use agent_framework_testkit::{FakeTransport, HttpReply};
    use serde_json::{Value, json};

    use crate::support::{added, before, platform};

    /// The body of a search with these filters.
    async fn body(filters: JsonMap) -> Value {
        let service = FakeTransport::new().otherwise(HttpReply::json(&json!([])));
        let client = Mem0Client::new(service.clone(), Mem0Service::Platform);
        let values = Values::new();
        client
            .search("test query", &filters, &values)
            .await
            .unwrap();
        service.bodies().remove(0)
    }

    #[tokio::test]
    async fn test_user_id_only() {
        let expected = json!({"query": "test query", "filters": {"user_id": "u1"}});
        assert_eq!(body(MemoryScope::user("u1").filters()).await, expected);
    }

    #[tokio::test]
    async fn test_all_params() {
        let scope = MemoryScope::new().with_agent("a1").with_application("app1");
        let filters = json!({"agent_id": "a1", "app_id": "app1"});
        let expected = json!({"query": "test query", "filters": filters});
        assert_eq!(body(scope.filters()).await, expected);
    }

    #[tokio::test]
    async fn test_excludes_none_values() {
        let body = body(MemoryScope::user("u1").filters()).await;
        assert!(body["filters"].get("app_id").is_none());
    }

    #[tokio::test]
    async fn test_no_run_id_in_search_filters() {
        let body = body(MemoryScope::user("u1").filters()).await;
        assert!(!body.to_string().contains("run_id"));
    }

    #[tokio::test]
    async fn test_oss_search_filters_reject_app_id() {
        let service = FakeTransport::new();
        let client = Mem0Client::new(service.clone(), Mem0Service::SelfHosted);
        let filters = MemoryScope::user("u1").with_application("app1").filters();
        let values = Values::new();
        let error = client
            .search("test query", &filters, &values)
            .await
            .unwrap_err();
        assert!(error.message().contains("application_id is not supported"));
        assert!(service.sent().is_empty());
    }

    #[tokio::test]
    async fn test_empty_when_no_params() {
        let filters = JsonMap::from_iter([("custom_key".to_owned(), "custom_val".into())]);
        let expected = json!({"query": "test query", "filters": {"custom_key": "custom_val"}});
        assert_eq!(body(filters).await, expected);
    }

    #[tokio::test]
    async fn test_before_run_application_only_fallback() {
        let memory = json!([{"id": "m1", "memory": "System configuration template"}]);
        let service = FakeTransport::new().reply(HttpReply::json(&memory));
        let application = MemoryScope::new().with_application("app_fallback_test");
        let provider = platform(&service)
            .store_for(application.clone())
            .search_for(application);
        let text = "Retrieve systemic fallback memory traces";
        let process = FreshProcess::start();
        let turn = before(&provider, vec![Message::user(text)]).await.unwrap();
        assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 69)));
        let expected = json!({"query": text, "filters": {"app_id": "app_fallback_test"}});
        assert_eq!(service.bodies(), [expected]);
        assert_eq!(added(&turn, "mem0").len(), 1);
    }
}
