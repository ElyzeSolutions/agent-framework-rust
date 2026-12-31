//! Port of `test_orchestration_context.py`.

mod test_durable_ai_agent_orchestration_context_get_agent {
    use agent_framework_durable::OrchestratedAgent;

    #[test]
    fn test_get_agent_shim_has_correct_name() {
        let agent = OrchestratedAgent::new("my_agent").unwrap();
        assert_eq!(agent.name(), "my_agent");
        assert!(OrchestratedAgent::new("").is_err());
    }
}

mod test_durable_ai_agent_orchestration_context_integration {
    use agent_framework_core::types::Message;
    use agent_framework_durable::OrchestratedAgent;
    use serde_json::json;

    use crate::caller::plain_answer;
    use crate::stage::{play, play_calls};

    #[tokio::test]
    async fn test_orchestration_agent_has_working_run_method() {
        let played = play(Ok(plain_answer(&["Hi"])), |context| {
            let agent = OrchestratedAgent::new("test_agent")?;
            let session = agent.create_session(context)?;
            Ok(json!(
                agent
                    .run(context, &[Message::user("Hello")], &session)?
                    .text()
            ))
        });
        assert_eq!(played.await.output(), "Hi");
    }

    #[tokio::test]
    async fn test_orchestration_agent_can_create_sessions() {
        let played = play_calls(0, Ok(json!(null)), |context| {
            let agent = OrchestratedAgent::new("test_agent")?;
            Ok(json!([
                agent.create_session(context)?,
                agent.create_session(context)?
            ]))
        });
        let played = played.await;
        let key = |number: usize| {
            let address = played.output()[number]["durable_session_id"]
                .as_str()
                .unwrap();
            address.strip_prefix("@test_agent@").unwrap().to_owned()
        };
        assert_ne!(key(0), key(1));
    }
}
