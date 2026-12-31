mod test_purview_policy_middleware {
    use agent_framework_core::Session;
    use agent_framework_core::types::Message;

    use super::super::{context, guard, hello, run, say};
    use crate::support::play::Checks;

    /// The ids of the conversation in both checks.
    async fn ids(input: Vec<Message>, service_id: Option<&str>) -> Vec<Option<String>> {
        let checks = Checks::new([Ok(false)]);
        let mut context = context(input);
        if let Some(id) = service_id {
            let session = Session::new();
            session.set_service_id(Some(id.into()));
            context.request.session = Some(session);
        }
        let passed = run(guard(&checks), context, say("Hi")).await;
        passed.answer().await.unwrap();
        checks.asked().into_iter().map(|it| it.session_id).collect()
    }

    fn in_conversation(id: &str) -> Vec<Message> {
        vec![Message::user("Hello").with_property("conversation_id", id)]
    }

    #[tokio::test]
    async fn test_middleware_uses_session_service_session_id_as_session_id() {
        let ids = ids(hello().request.input, Some("thread-123")).await;
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0].as_deref(), Some("thread-123"));
    }

    #[tokio::test]
    async fn test_middleware_uses_message_conversation_id_as_session_id() {
        let ids = ids(in_conversation("conv-456"), None).await;
        assert_eq!(ids, vec![Some("conv-456".to_owned()); 2]);
    }

    #[tokio::test]
    async fn test_middleware_session_id_takes_precedence_over_message_conversation_id() {
        let ids = ids(in_conversation("conv-456"), Some("thread-789")).await;
        assert_eq!(ids[0].as_deref(), Some("thread-789"));
    }

    #[tokio::test]
    async fn test_middleware_passes_none_session_id_when_not_available() {
        assert_eq!(ids(hello().request.input, None).await, [None, None]);
    }

    #[tokio::test]
    async fn test_middleware_session_id_used_in_post_check() {
        let ids = ids(hello().request.input, Some("thread-999")).await;
        assert_eq!(ids[1].as_deref(), Some("thread-999"));
    }
}
