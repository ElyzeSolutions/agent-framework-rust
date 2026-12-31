mod test_purview_policy_middleware_blocked_response_envelope {
    use agent_framework_core::AgentStream;
    use agent_framework_core::types::{
        AgentResponse, ContinuationToken, FinishReason, Message, Raw, Role,
    };
    use serde_json::json;

    use super::super::{ends_with, guard, hello, run, say};
    use crate::support::play::Checks;

    fn token() -> ContinuationToken {
        ContinuationToken(json!({"token": "resume-me"}).as_object().cloned().unwrap())
    }

    fn evaluated() -> AgentResponse {
        AgentResponse {
            response_id: Some("resp-1".to_owned()),
            agent_id: Some("agent-1".to_owned()),
            created_at: Some("2024-01-01T00:00:00Z".to_owned()),
            finish_reason: Some(FinishReason::STOP),
            continuation_token: Some(token()),
            additional_properties: json!({"custom": "value"}).as_object().cloned().unwrap(),
            raw: Raw::new("confidential"),
            ..AgentResponse::new(vec![Message::assistant("confidential")])
        }
    }

    async fn blocked() -> AgentResponse {
        let checks = Checks::blocks_answer(true);
        let stream = AgentStream::from_response(evaluated());
        let passed = run(guard(&checks), hello(), stream).await;
        passed.answer().await.unwrap()
    }

    #[tokio::test]
    async fn test_control_fields_are_carried_over() {
        let (blocked, evaluated) = (blocked().await, evaluated());
        assert_eq!(blocked.response_id, evaluated.response_id);
        assert_eq!(blocked.agent_id, evaluated.agent_id);
        assert_eq!(blocked.created_at, evaluated.created_at);
        assert_eq!(blocked.finish_reason, Some(FinishReason::STOP));
        assert_eq!(blocked.continuation_token, Some(token()));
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
        let passed = run(guard(&checks), hello(), say("no")).await;
        let blocked = passed.answer().await.unwrap();
        assert_eq!(blocked.response_id, None);
        assert_eq!(blocked.continuation_token, None);
        assert_eq!(blocked.messages[0].role, Role::SYSTEM);
    }

    #[tokio::test]
    async fn test_a_blocked_streamed_run_keeps_the_envelope() {
        let checks = Checks::blocks_answer(true);
        let stream = ends_with("confidential", evaluated());
        let passed = run(guard(&checks), hello(), stream).await;
        let (updates, answer) = passed.read().await;
        assert!(updates.iter().all(|it| !it.text().contains("confidential")));
        let answer = answer.unwrap();
        assert_eq!(answer.continuation_token, Some(token()));
        assert_eq!(answer.response_id.as_deref(), Some("resp-1"));
    }
}
