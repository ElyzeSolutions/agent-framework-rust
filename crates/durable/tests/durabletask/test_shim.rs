//! Port of `test_shim.py`.

use agent_framework_core::{AgentExt, IntoMessages};
use agent_framework_durable::DurableRunRequest;

use crate::caller::Counter;

/// The request that a run sends.
async fn sent(input: impl IntoMessages) -> DurableRunRequest {
    let desk = Counter::default();
    desk.agent("test_agent", 1).run(input).await.unwrap();
    assert_eq!(desk.signals()[0].entity.name(), "dafx-test_agent");
    desk.request()
}

mod test_durable_ai_agent_message_normalization {
    use agent_framework_core::types::{Content, Message, Role};
    use serde_json::json;

    use super::sent;

    #[tokio::test(start_paused = true)]
    async fn test_run_accepts_string_message() {
        let request = sent("Hello, world!").await;
        assert_eq!(request.message, "Hello, world!");
        assert_eq!(request.context_messages, None);
    }

    #[tokio::test(start_paused = true)]
    async fn test_run_accepts_chat_message() {
        assert_eq!(
            sent(Message::user("Test message")).await.message,
            "Test message"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_run_accepts_list_of_strings() {
        let request = sent(["First message", "Second message"]).await;
        assert_eq!(request.message, "First message\nSecond message");
    }

    #[tokio::test(start_paused = true)]
    async fn test_run_accepts_list_of_chat_messages() {
        let answer = Message::new(Role::ASSISTANT, vec![Content::text("Message 2")]);
        let request = sent([Message::user("Message 1"), answer]).await;
        assert_eq!(request.message, "Message 1\nMessage 2");
        // The agent also learns who wrote what.
        let messages = request.context_messages.unwrap();
        let roles: Vec<_> = messages.iter().map(|message| &message["role"]).collect();
        assert_eq!(roles, [&json!("user"), &json!("assistant")]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_run_handles_none_message() {
        assert_eq!(sent(()).await.message, "");
    }

    #[tokio::test(start_paused = true)]
    async fn test_run_handles_empty_list() {
        assert_eq!(sent(Vec::<Message>::new()).await.message, "");
    }
}

mod test_durable_ai_agent_parameter_flow {
    use agent_framework_core::{AgentExt, ChatOptions, ResponseFormat, Session};
    use agent_framework_durable::{AgentSessionId, DurableSession};

    use crate::caller::Counter;

    #[tokio::test(start_paused = true)]
    async fn test_run_forwards_session_parameter() {
        let desk = Counter::default();
        let agent = desk.agent("test_agent", 1);
        let address = AgentSessionId::new("test_agent", "test-session");
        let session = DurableSession::at(&address).session;
        agent.run("message").session(&session).await.unwrap();
        assert_eq!(desk.signals()[0].entity.key(), "test-session");
        assert_eq!(desk.reads()[0].key(), "test-session");
        // A session without an address gets one, and the next run goes to the same conversation.
        let session = Session::new();
        for _ in 0..2 {
            agent.run("message").session(&session).await.unwrap();
        }
        let signals = desk.signals();
        assert_eq!(signals[1].entity, signals[2].entity);
        assert_ne!(signals[1].entity.key(), "test-session");
    }

    #[tokio::test(start_paused = true)]
    async fn test_run_forwards_response_format() {
        let desk = Counter::default();
        let options = ChatOptions {
            response_format: Some(ResponseFormat::JsonObject),
            ..ChatOptions::default()
        };
        let agent = desk.agent("test_agent", 1);
        agent.run("message").options(options).await.unwrap();
        assert_eq!(
            desk.request().response_format,
            Some(ResponseFormat::JsonObject)
        );
    }
}

mod test_durable_ai_supports_agent_run_compliance {
    use agent_framework_core::Agent;

    use crate::caller::Counter;

    #[test]
    fn test_agent_has_required_properties() {
        let agent = Counter::default().agent("test_agent", 1);
        let text = agent.info().description.clone();
        assert_eq!(text.as_deref(), Some("Durable agent proxy for test_agent"));
    }

    #[test]
    fn test_agent_id_defaults_to_name() {
        let agent = Counter::default().agent("my_agent", 1);
        assert_eq!((&*agent.info().id, agent.name()), ("my_agent", "my_agent"));
    }

    #[test]
    fn test_agent_id_can_be_customized() {
        let agent = Counter::default().agent("my_agent", 1).with_id("custom-id");
        assert_eq!((&*agent.info().id, agent.name()), ("custom-id", "my_agent"));
    }
}

mod test_durable_ai_agent_session_management {
    use agent_framework_core::Session;
    use serde_json::json;

    use crate::caller::Counter;

    #[test]
    fn test_create_session_delegates_to_executor() {
        let session = Counter::default().agent("test_agent", 1).create_session();
        assert_eq!(session.address().unwrap().unwrap().name, "test_agent");
    }

    #[test]
    fn test_get_session_forwards_service_session_id() {
        let own = Session::with_id("local-456");
        own.set_service_id(Some(json!("svc-123")));
        let agent = Counter::default().agent("test_agent", 1);
        let session = agent.open_session(own).unwrap();
        assert_eq!(session.session.id(), "local-456");
        assert_eq!(session.session.service_id(), Some(json!("svc-123")));
        assert_eq!(session.address().unwrap().unwrap().name, "test_agent");
    }
}
