mod test_copilot_studio_agent {
    use std::time::Duration;

    use agent_framework_copilotstudio::{
        ConnectionSettings, CopilotStudioAgent, CopilotStudioAgentBuilder, StreamLimits,
    };
    use agent_framework_core::telemetry::FreshProcess;
    use agent_framework_core::types::{
        AgentResponse, Content, Error, ErrorKind, MergeMode, Message, Role,
    };
    use agent_framework_core::{Agent, AgentExt, Environment, Secret, Session};
    use agent_framework_testkit::in_time;
    use futures_util::StreamExt as _;

    use crate::listener::listen;
    use crate::service::{Service, activity, events, question, started};

    /// A builder that sees only these variables, and a token when there is no other way.
    fn from_environment(values: [&str; 4]) -> Error {
        let names = ["ENVIRONMENTID", "SCHEMANAME", "TENANTID", "AGENTAPPID"];
        let mut environment = Environment::empty();
        for (name, value) in names.into_iter().zip(values) {
            environment = environment.with(format!("COPILOTSTUDIOAGENT__{name}"), value);
        }
        let error = CopilotStudioAgent::builder()
            .environment(environment)
            .build();
        let error = error.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        error
    }

    fn builder() -> CopilotStudioAgentBuilder {
        let builder = CopilotStudioAgent::builder().environment(Environment::empty());
        builder
            .environment_id("env-id")
            .agent_identifier("agent-id")
            .token("fake-token")
    }

    #[test]
    fn test_init_missing_environment_id() {
        let error = CopilotStudioAgent::builder()
            .environment(Environment::empty().with("COPILOTSTUDIOAGENT__SCHEMANAME", "test-bot"))
            .build();
        assert!(
            error
                .unwrap_err()
                .to_string()
                .contains("environment ID is required")
        );
    }

    #[test]
    fn test_init_missing_bot_id() {
        let environment =
            Environment::empty().with("COPILOTSTUDIOAGENT__ENVIRONMENTID", "test-env");
        let error = CopilotStudioAgent::builder()
            .environment(environment)
            .build();
        assert!(error.unwrap_err().to_string().contains("agent identifier"));
    }

    #[test]
    fn test_init_missing_tenant_id() {
        let error = from_environment(["test-env", "test-bot", "", "test-client"]);
        assert!(error.to_string().contains("tenant ID is required"));
    }

    #[test]
    fn test_init_missing_client_id() {
        let error = from_environment(["test-env", "test-bot", "test-tenant", ""]);
        assert!(error.to_string().contains("client ID is required"));
    }

    #[test]
    fn test_init_with_client() {
        let limits = StreamLimits {
            line: 77,
            ..StreamLimits::default()
        };
        let client = Service::default().agent_with(|client| client.with_limits(limits));
        let agent = CopilotStudioAgent::builder().client(client.client().clone());
        let agent = agent.build().unwrap();
        assert_eq!(agent.client().limits(), limits);
        assert!(!agent.info().id.is_empty());
    }

    #[tokio::test]
    async fn test_init_unwraps_token_for_client() {
        let answer = events(&[activity("message", "Test response", "test-id")]);
        let (address, heads) = listen(answer).await;
        let builder = || {
            let builder = CopilotStudioAgent::builder().environment(Environment::empty());
            builder.direct_connect_url(&address)
        };
        for agent in [
            builder().token("fake-token"),
            builder().token(Secret::from("fake-token")),
        ] {
            let session = known_conversation();
            let agent = agent.build().unwrap();
            check(
                &in_time(agent.run("test message").session(&session))
                    .await
                    .unwrap(),
            );
        }
        let heads = heads.lock().unwrap().clone();
        assert_eq!(heads.len(), 2);
        for head in heads {
            assert!(
                head.starts_with("post /agent/conversations/existing-conversation-id?api-version=")
            );
            assert!(head.contains("authorization: bearer fake-token\r\n"));
        }
    }

    #[test]
    fn test_init_applies_default_read_bufsize() {
        let agent = builder().build().unwrap();
        assert_eq!(agent.client().limits().line, StreamLimits::DEFAULT_LINE);
    }

    #[test]
    fn test_init_respects_custom_client_session_settings() {
        let limits = StreamLimits {
            line: 123,
            silence: Some(Duration::from_secs(9)),
            ..StreamLimits::default()
        };
        let agent = builder().limits(limits).build().unwrap();
        assert_eq!(agent.client().limits(), limits);
    }

    #[test]
    fn test_init_injects_default_read_bufsize_into_partial_settings() {
        let limits = StreamLimits {
            silence: Some(Duration::from_secs(9)),
            ..StreamLimits::default()
        };
        let agent = builder().limits(limits).build().unwrap();
        assert_eq!(agent.client().limits().line, StreamLimits::DEFAULT_LINE);
        assert_eq!(
            agent.client().limits().silence,
            Some(Duration::from_secs(9))
        );
    }

    fn settings() -> ConnectionSettings {
        ConnectionSettings {
            environment_id: "env-id".into(),
            agent_identifier: "agent-id".into(),
            ..ConnectionSettings::default()
        }
    }

    fn with_settings(settings: ConnectionSettings) -> CopilotStudioAgent {
        let builder = CopilotStudioAgent::builder().environment(Environment::empty());
        builder
            .settings(settings)
            .token(Secret::from("fake-token"))
            .build()
            .unwrap()
    }

    #[test]
    fn test_init_applies_default_read_bufsize_to_supplied_settings() {
        let agent = with_settings(settings());
        assert_eq!(agent.client().limits().line, StreamLimits::DEFAULT_LINE);
    }

    #[test]
    fn test_init_supplied_settings_keep_explicit_read_bufsize() {
        let mut settings = settings();
        settings.limits.line = 42;
        assert_eq!(with_settings(settings).client().limits().line, 42);
    }

    #[test]
    fn test_init_empty_environment_id() {
        let error = from_environment(["", "test-bot", "test-tenant", "test-client"]);
        assert!(error.to_string().contains("environment ID is required"));
    }

    #[test]
    fn test_init_empty_schema_name() {
        let error = from_environment(["test-env", "", "test-tenant", "test-client"]);
        assert!(error.to_string().contains("agent identifier"));
    }

    fn one_answer() -> Service {
        let service = Service::default().then(&[started("test-conversation-id")]);
        service.then(&[activity("message", "Test response", "test-id")])
    }

    fn check(response: &AgentResponse) {
        let [message] = &response.messages[..] else {
            panic!("one message, not {}", response.messages.len());
        };
        assert_eq!(message.role, Role::ASSISTANT);
        assert_eq!(message.contents[0].as_text(), Some("Test response"));
    }

    #[tokio::test]
    async fn test_run_with_string_message() {
        let process = FreshProcess::start();
        check(&one_answer().agent().run("test message").await.unwrap());
        assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 63)));
    }

    #[tokio::test]
    async fn test_run_with_chat_message() {
        let message = Message::new(Role::USER, vec![Content::text("test message")]);
        check(&one_answer().agent().run(message).await.unwrap());
    }

    #[tokio::test]
    async fn test_run_with_session() {
        let session = Session::new();
        let response = one_answer()
            .agent()
            .run("test message")
            .session(&session)
            .await;
        check(&response.unwrap());
        assert_eq!(session.service_id(), Some("test-conversation-id".into()));
    }

    #[tokio::test]
    async fn test_run_start_conversation_failure() {
        let error = Service::default()
            .then(&[])
            .agent()
            .run("test message")
            .await;
        let error = error.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Failed to start a new conversation")
        );
    }

    fn one_part() -> Service {
        let service = Service::default().then(&[started("test-conversation-id")]);
        service.then(&[activity("typing", "Streaming response", "test-typing-id")])
    }

    #[tokio::test]
    async fn test_run_streaming_with_string_message() {
        let agent = one_part().agent();
        let updates: Vec<_> = agent.run("test message").stream().collect().await;
        let [Ok(update)] = &updates[..] else {
            panic!("one update, not {updates:?}");
        };
        assert_eq!(update.contents[0].as_text(), Some("Streaming response"));
        assert_eq!(update.contents[0].merge_mode, Some(MergeMode::Append));
    }

    #[tokio::test]
    async fn test_run_streaming_with_session() {
        let (agent, session) = (one_part().agent(), Session::new());
        let stream = agent.run("test message").session(&session).stream();
        let updates: Vec<_> = stream.collect().await;
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].as_ref().unwrap().text(), "Streaming response");
        assert_eq!(session.service_id(), Some("test-conversation-id".into()));
    }

    fn known_conversation() -> Session {
        let session = Session::new();
        session.set_service_id(Some("existing-conversation-id".into()));
        session
    }

    /// There was one request: the question in the known conversation.
    fn check_only_question(service: &Service, session: &Session) {
        assert_eq!(
            session.service_id(),
            Some("existing-conversation-id".into())
        );
        let requests = service.requests();
        let [(path, body)] = &requests[..] else {
            panic!("one request, not {requests:?}");
        };
        assert_eq!(path, "conversations/existing-conversation-id");
        assert_eq!(question(body), "test message");
    }

    #[tokio::test]
    async fn test_run_reuses_existing_conversation() {
        let service = Service::default().then(&[activity("message", "Test response", "test-id")]);
        let session = known_conversation();
        let response = service.agent().run("test message").session(&session).await;
        check(&response.unwrap());
        check_only_question(&service, &session);
    }

    #[tokio::test]
    async fn test_run_streaming_reuses_existing_conversation() {
        let service = Service::default().then(&[activity("typing", "Streaming response", "id")]);
        let session = known_conversation();
        let stream = service
            .agent()
            .run("test message")
            .session(&session)
            .stream();
        assert_eq!(stream.collect::<Vec<_>>().await.len(), 1);
        check_only_question(&service, &session);
    }

    #[tokio::test]
    async fn test_run_streaming_no_typing_activity() {
        let service = Service::default().then(&[started("test-conversation-id")]);
        let service = service.then(&[activity("message", "Message response", "test-message-id")]);
        let stream = service.agent().run("test message").stream();
        assert_eq!(stream.collect::<Vec<_>>().await.len(), 0);
    }

    #[tokio::test]
    async fn test_run_multiple_activities() {
        let service = Service::default().then(&[started("test-conversation-id")]);
        let service = service.then(&[
            activity("message", "First response", "test-id-1"),
            activity("message", "Second response", "test-id-2"),
        ]);
        let response = service.agent().run("test message").await.unwrap();
        assert_eq!(response.messages.len(), 2);
        assert_eq!(response.response_id.as_deref(), Some("test-id-1"));
    }

    #[tokio::test]
    async fn test_run_list_of_messages() {
        let service = one_answer();
        let messages = vec![Message::user("Hello"), Message::user("How are you?")];
        check(&service.agent().run(messages).await.unwrap());
        assert_eq!(question(&service.requests()[1].1), "Hello\nHow are you?");
    }

    #[tokio::test]
    async fn test_run_streaming_start_conversation_failure() {
        let agent = Service::default().then(&[]).agent();
        let error = agent.run("test message").stream().next().await;
        let error = error.unwrap().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Failed to start a new conversation")
        );
    }
}
