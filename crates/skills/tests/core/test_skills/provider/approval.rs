//! When a person must say yes.

mod test_skills_provider_factories {
    use agent_framework_core::Tool;
    use agent_framework_core::types::FunctionCall;
    use agent_framework_skills::{SkillsProvider, approve_all_skill_tools, approve_reading_skills};
    use serde_json::json;

    use super::super::super::support::{my_skill, ready, says};

    fn provider() -> SkillsProvider {
        SkillsProvider::new([my_skill().with_script(says("s1", "")).unwrap()])
    }

    /// For each of the three tools: must a person say yes?
    async fn needed(provider: SkillsProvider) -> [bool; 3] {
        let ready = ready(&provider).await;
        assert_eq!(
            ready.tool_names(),
            ["load_skill", "read_skill_resource", "run_skill_script"]
        );
        let needed: Vec<_> = ready.tools.iter().map(Tool::spec).collect();
        [0, 1, 2].map(|tool| needed[tool].needs_approval)
    }

    #[tokio::test]
    async fn test_all_tools_require_approval_by_default() {
        assert_eq!(needed(provider()).await, [true, true, true]);
    }

    #[tokio::test]
    async fn test_disable_load_skill_approval_only() {
        let provider = provider().load_without_approval();
        assert_eq!(needed(provider).await, [false, true, true]);
    }

    #[tokio::test]
    async fn test_disable_read_skill_resource_approval_only() {
        let provider = provider().read_without_approval();
        assert_eq!(needed(provider).await, [true, false, true]);
    }

    #[tokio::test]
    async fn test_disable_run_skill_script_approval_only() {
        let provider = provider().run_without_approval();
        assert_eq!(needed(provider).await, [true, true, false]);
    }

    #[tokio::test]
    async fn test_disable_all_approvals() {
        let provider = provider()
            .load_without_approval()
            .read_without_approval()
            .run_without_approval();
        assert_eq!(needed(provider).await, [false, false, false]);
    }

    fn local(name: &str) -> FunctionCall {
        FunctionCall::new("c1", name, "{}")
    }

    /// The same call, but a server runs it. Old data says so with a property.
    fn hosted(name: &str) -> FunctionCall {
        let json = json!({
            "type": "function_call",
            "call_id": "c1",
            "name": name,
            "arguments": "{}",
            "additional_properties": {"server_label": "remote"},
        });
        let content: agent_framework_core::types::Content = serde_json::from_value(json).unwrap();
        content.as_function_call().unwrap().clone()
    }

    #[test]
    fn test_read_only_tools_auto_approval_rule() {
        for name in ["load_skill", "read_skill_resource"] {
            assert!(approve_reading_skills(&local(name)));
            assert!(!approve_reading_skills(&hosted(name)));
        }
        for name in ["run_skill_script", "some_other_tool"] {
            assert!(!approve_reading_skills(&local(name)));
        }
    }

    #[test]
    fn test_all_tools_auto_approval_rule() {
        for name in ["load_skill", "read_skill_resource", "run_skill_script"] {
            assert!(approve_all_skill_tools(&local(name)));
            assert!(!approve_all_skill_tools(&hosted(name)));
        }
        assert!(!approve_all_skill_tools(&local("some_other_tool")));
    }
}

mod test_source_composition {
    use agent_framework_skills::{DeduplicatingSkillsSource, InMemorySkillsSource, SkillsProvider};

    use super::super::super::support::{my_skill, ready, says};

    #[tokio::test]
    async fn test_script_approval_on_provider() {
        let skill = my_skill().with_script(says("s1", "")).unwrap();
        let source = DeduplicatingSkillsSource::new(InMemorySkillsSource::new([skill]));
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert!(ready.tool("run_skill_script").spec().needs_approval);
    }
}
