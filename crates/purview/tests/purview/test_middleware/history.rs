mod test_purview_policy_middleware_durable_history {
    use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
    use agent_framework_core::MiddlewareSet;

    use super::super::guard;
    use crate::durable::{BLOCKED, PROMPT, REPLY, model, run};
    use crate::support::play::Checks;

    /// An agent with the check around the whole run.
    fn agent(is_blocked: bool) -> ChatAgentBuilder {
        let guard = guard(&Checks::blocks_answer(is_blocked));
        ChatAgent::builder(model()).middleware(MiddlewareSet::new().with_agent(guard))
    }

    #[tokio::test]
    async fn test_blocked_response_is_replaced_for_the_caller_but_stays_in_history() {
        for is_streamed in [false, true] {
            let (text, stored) = run(agent(true), is_streamed).await;
            assert_eq!(text, BLOCKED);
            assert_eq!(stored, [PROMPT, REPLY]);
        }
    }

    #[tokio::test]
    async fn test_allowed_response_still_becomes_history() {
        for is_streamed in [false, true] {
            let (text, stored) = run(agent(false), is_streamed).await;
            assert_eq!(text, REPLY);
            assert_eq!(stored, [PROMPT, REPLY]);
        }
    }
}
