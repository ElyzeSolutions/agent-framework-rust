mod test_purview_chat_policy_middleware_durable_history {
    use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
    use agent_framework_core::MiddlewareSet;

    use super::super::guard;
    use crate::durable::{BLOCKED, PROMPT, REPLY, model, run};
    use crate::support::play::Checks;

    /// An agent with the check around each model call.
    fn agent(is_blocked: bool, saves_each_call: bool) -> ChatAgentBuilder {
        let guard = guard(&Checks::blocks_answer(is_blocked));
        ChatAgent::builder(model())
            .middleware(MiddlewareSet::new().with_chat(guard))
            .save_each_call(saves_each_call)
    }

    #[tokio::test]
    async fn test_blocked_response_is_replaced_before_the_turn_is_stored() {
        for is_streamed in [false, true] {
            let (text, stored) = run(agent(true, false), is_streamed).await;
            assert_eq!(text, BLOCKED);
            assert_eq!(stored, [PROMPT, BLOCKED]);
        }
    }

    #[tokio::test]
    async fn test_blocked_response_stays_in_history_when_written_per_service_call() {
        for is_streamed in [false, true] {
            let (text, stored) = run(agent(true, true), is_streamed).await;
            assert_eq!(text, BLOCKED);
            assert_eq!(stored, [PROMPT, REPLY]);
        }
    }

    #[tokio::test]
    async fn test_allowed_response_still_becomes_history() {
        for (is_streamed, saves_each_call) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let (text, stored) = run(agent(false, saves_each_call), is_streamed).await;
            assert_eq!(text, REPLY);
            assert_eq!(stored, [PROMPT, REPLY]);
        }
    }
}
