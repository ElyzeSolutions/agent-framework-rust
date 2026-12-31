//! The parts that a provider gives to an agent.

mod test_secure_agent_config {
    use std::num::NonZeroUsize;

    use agent_framework_core::{ContextProvider, Instructions, Tool};
    use agent_framework_security::{
        LabelTracker, PolicyEnforcer, SECURITY_INSTRUCTIONS, SecureAgent,
    };
    use serde_json::json;

    use super::super::guard::{pending_below, restricted};
    use super::super::secured::{Talk, chain};

    #[test]
    fn test_create_config_defaults() {
        let secure = SecureAgent::default();
        assert_eq!(secure.id(), "secure_agent");
        assert_eq!(chain(&secure).len(), 2);
        assert_eq!(chain(&SecureAgent::default().without_policy()).len(), 1);
    }

    #[tokio::test]
    async fn test_create_config_with_options() {
        // An untrusted conversation may start only the tool that has a name in the list.
        for (allowed, runs) in [("restricted_function", 1), ("search", 0)] {
            let policy = PolicyEnforcer::new().allow_untrusted([allowed]);
            let secure = SecureAgent::new(LabelTracker::new(), policy);
            let (tool, seen) = restricted(json!({}));
            let client = super::super::secured::calls("restricted_function");
            let talk = Talk::with(client, secure).tool(&tool);
            let scope = talk.secure.scope(&talk.session);
            let label = agent_framework_security::Label::untrusted();
            scope.set_context_label(&label).unwrap();
            talk.say("Start").await;
            assert_eq!(seen.lock().unwrap().len(), runs);
        }
    }

    #[tokio::test]
    async fn test_max_pending_approvals_accepts_positive_int() {
        let policy = PolicyEnforcer::new().ask_person();
        let policy = policy.max_pending_approvals(NonZeroUsize::MIN);
        let secure = SecureAgent::new(LabelTracker::new(), policy);
        let (tool, _) = restricted(json!({}));
        let call = |id: &str| {
            let call = agent_framework_core::types::FunctionCall::new(id, tool.name(), "{}");
            agent_framework_core::types::Content::from(call)
        };
        let both = agent_framework_testkit::answer(vec![call("one"), call("two")]);
        let client = agent_framework_testkit::FakeClient::new([both]);
        let talk = Talk::with(client, secure).tool(&tool);
        let scope = talk.secure.scope(&talk.session);
        let label = agent_framework_security::Label::untrusted();
        scope.set_context_label(&label).unwrap();
        talk.say("Start").await;
        assert_eq!(pending_below(&talk.session, "secure_agent").len(), 1);
    }

    #[test]
    fn test_get_tools_returns_security_tools() {
        let tools = SecureAgent::default().tools();
        let names: Vec<&str> = tools.iter().map(Tool::name).collect();
        assert_eq!(names, ["quarantined_llm", "inspect_variable"]);
    }

    #[tokio::test]
    async fn test_get_instructions_returns_string() {
        assert!(SECURITY_INSTRUCTIONS.contains("quarantined_llm"));
        assert!(SECURITY_INSTRUCTIONS.contains("inspect_variable"));
        // The model gets them, and the tools too.
        let talk = Talk::new(agent_framework_testkit::FakeClient::default());
        talk.say("Hi").await;
        let options = &talk.client.requests()[0].options;
        let text = options.instructions.as_ref().unwrap();
        assert_eq!(*text, Instructions::from(SECURITY_INSTRUCTIONS));
        assert_eq!(options.tools.len(), 2);
    }

    #[tokio::test]
    async fn test_inspect_variable_uses_generic_approval_mode() {
        let tools = SecureAgent::default().tools();
        assert!(tools.iter().all(|tool| !tool.spec().needs_approval));
    }
}
