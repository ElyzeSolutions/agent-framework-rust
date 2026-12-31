//! What Mem0 learns from.

mod test_after_run {
    use agent_framework_core::types::{Content, Message};
    use agent_framework_mem0::MemoryScope;
    use agent_framework_testkit::FakeTransport;
    use serde_json::json;

    use crate::support::{after, platform, self_hosted};

    #[tokio::test]
    async fn test_stores_input_and_response() {
        let service = FakeTransport::new();
        let provider = platform(&service).store_for(MemoryScope::user("u1"));
        let (input, answer) = (Message::user("question"), Message::assistant("answer"));
        after(&provider, vec![input], vec![answer]).await.unwrap();
        assert_eq!(service.paths(), ["POST v3/memories/add/"]);
        let messages = json!([{"role": "user", "content": "question"}, {"role": "assistant", "content": "answer"}]);
        let expected = json!({"messages": messages, "filters": {"user_id": "u1"}});
        assert_eq!(service.bodies(), [expected]);
    }

    #[tokio::test]
    async fn test_only_stores_user_assistant_system() {
        let service = FakeTransport::new();
        let provider = platform(&service).store_for(MemoryScope::user("u1"));
        let tool = Message::tool(vec![Content::text("tool output")]);
        let input = vec![Message::system("rules"), Message::user("hello"), tool];
        after(&provider, input, vec![Message::assistant("reply")])
            .await
            .unwrap();
        let bodies = service.bodies();
        let messages = bodies[0]["messages"].as_array().unwrap();
        let roles: Vec<_> = messages.iter().map(|message| &message["role"]).collect();
        assert_eq!(roles, ["system", "user", "assistant"]);
    }

    #[tokio::test]
    async fn test_skips_empty_messages() {
        let service = FakeTransport::new();
        let provider = platform(&service).store_for(MemoryScope::user("u1"));
        let input = vec![Message::user(""), Message::user("   ")];
        after(&provider, input, Vec::new()).await.unwrap();
        assert!(service.sent().is_empty());
    }

    #[tokio::test]
    async fn test_no_run_id_in_storage() {
        let service = FakeTransport::new();
        let provider = platform(&service).store_for(MemoryScope::user("u1"));
        let (input, answer) = (Message::user("hi"), Message::assistant("hey"));
        after(&provider, vec![input], vec![answer]).await.unwrap();
        assert!(!service.bodies()[0].to_string().contains("run_id"));
    }

    #[tokio::test]
    async fn test_validates_filters() {
        let service = FakeTransport::new();
        let (input, answer) = (Message::user("hi"), Message::assistant("hey"));
        let result = after(&platform(&service), vec![input], vec![answer]).await;
        let error = result.unwrap_err();
        assert!(error.message().contains("At least one of the filters"));
        assert!(service.sent().is_empty());
    }

    #[tokio::test]
    async fn test_platform_stores_identity_fields_in_filters() {
        let service = FakeTransport::new();
        let scope = MemoryScope::user("u1")
            .with_agent("a1")
            .with_application("app1");
        let provider = platform(&service).store_for(scope);
        after(&provider, vec![Message::user("hi")], Vec::new())
            .await
            .unwrap();
        let expected = json!({
            "messages": [{"role": "user", "content": "hi"}],
            "filters": {"user_id": "u1", "agent_id": "a1", "app_id": "app1"},
        });
        assert_eq!(service.bodies(), [expected]);
    }

    #[tokio::test]
    async fn test_oss_stores_identity_fields_as_direct_kwargs() {
        let service = FakeTransport::new();
        let provider = self_hosted(&service).store_for(MemoryScope::user("u1").with_agent("a1"));
        after(&provider, vec![Message::user("hi")], Vec::new())
            .await
            .unwrap();
        assert_eq!(service.paths(), ["POST memories"]);
        let messages = json!([{"role": "user", "content": "hi"}]);
        let expected = json!({"messages": messages, "user_id": "u1", "agent_id": "a1"});
        assert_eq!(service.bodies(), [expected]);
    }

    #[tokio::test]
    async fn test_oss_storage_omits_unset_identity_fields() {
        for (scope, present, absent) in [
            (MemoryScope::user("x1"), "user_id", "agent_id"),
            (MemoryScope::new().with_agent("x1"), "agent_id", "user_id"),
        ] {
            let service = FakeTransport::new();
            let provider = self_hosted(&service).store_for(scope);
            after(&provider, vec![Message::user("hi")], Vec::new())
                .await
                .unwrap();
            let body = &service.bodies()[0];
            assert_eq!(body[present], "x1");
            assert!(body.get(absent).is_none() && body.get("filters").is_none());
        }
    }

    #[tokio::test]
    async fn test_oss_storage_rejects_application_id() {
        let service = FakeTransport::new();
        let scope = MemoryScope::user("u1").with_application("app1");
        let provider = self_hosted(&service).store_for(scope);
        let result = after(&provider, vec![Message::user("hi")], Vec::new()).await;
        assert!(
            result
                .unwrap_err()
                .message()
                .contains("application_id is not supported")
        );
        assert!(service.sent().is_empty());
    }
}
