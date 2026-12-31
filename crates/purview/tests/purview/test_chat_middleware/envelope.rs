mod test_purview_chat_policy_middleware_blocked_response_envelope {
    use agent_framework_core::ChatStream;
    use agent_framework_core::types::{
        ChatResponse, ContinuationToken, FinishReason, Message, Raw, Role,
    };
    use serde_json::json;

    use super::super::{call, guard, hello, say};
    use crate::support::play::Checks;

    fn evaluated() -> ChatResponse {
        let token = json!({"token": "resume-me"}).as_object().cloned().unwrap();
        ChatResponse {
            response_id: Some("resp-1".to_owned()),
            conversation_id: Some("conv-1".to_owned()),
            model: Some("model-1".to_owned()),
            created_at: Some("2024-01-01T00:00:00Z".to_owned()),
            finish_reason: Some(FinishReason::STOP),
            continuation_token: Some(ContinuationToken(token)),
            additional_properties: json!({"custom": "value"}).as_object().cloned().unwrap(),
            raw: Raw::new("confidential"),
            ..ChatResponse::new(vec![Message::assistant("confidential")])
        }
    }

    async fn blocked() -> ChatResponse {
        let checks = Checks::blocks_answer(true);
        let stream = ChatStream::from_response(evaluated());
        let passed = call(guard(&checks), hello(), stream).await;
        passed.answer().await.unwrap()
    }

    #[tokio::test]
    async fn test_control_fields_are_carried_over() {
        let (blocked, evaluated) = (blocked().await, evaluated());
        assert_eq!(blocked.response_id, evaluated.response_id);
        assert_eq!(blocked.conversation_id, evaluated.conversation_id);
        assert_eq!(blocked.model, evaluated.model);
        assert_eq!(blocked.created_at, evaluated.created_at);
        assert_eq!(blocked.finish_reason, Some(FinishReason::STOP));
        assert_eq!(blocked.continuation_token, evaluated.continuation_token);
        assert_eq!(blocked.additional_properties["custom"], "value");
    }

    #[tokio::test]
    async fn test_only_the_messages_are_replaced() {
        let blocked = blocked().await;
        assert_eq!(blocked.messages.len(), 1);
        assert_eq!(blocked.messages[0].role, Role::SYSTEM);
        assert_eq!(blocked.text(), "Response blocked by policy");
    }

    #[tokio::test]
    async fn test_the_provider_payload_is_not_carried_over() {
        assert!(blocked().await.raw.is_empty());
    }

    #[tokio::test]
    async fn test_a_blocked_prompt_has_no_response_to_carry_from() {
        let checks = Checks::new([Ok(true)]);
        let passed = call(guard(&checks), hello(), say("no")).await;
        let blocked = passed.answer().await.unwrap();
        assert_eq!(blocked.response_id, None);
        assert_eq!(blocked.continuation_token, None);
        assert_eq!(blocked.messages[0].role, Role::SYSTEM);
    }
}
