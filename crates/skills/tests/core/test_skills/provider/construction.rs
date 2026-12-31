//! What a provider is made of, and which tools it gives.

use agent_framework_core::ContextProvider;
use agent_framework_skills::{InlineSkill, SkillsProvider};

use super::super::support::{document, my_skill, ready, ready_with, says, skill};

const ALL_TOOLS: [&str; 3] = ["load_skill", "read_skill_resource", "run_skill_script"];

mod test_skills_provider_code_skill {
    use super::*;

    #[tokio::test]
    async fn test_code_skill_only() {
        let ready = ready_with(skill(
            "prog-skill",
            "A code-defined skill.",
            "Do the thing.",
        ))
        .await;
        assert_eq!(ready.skills(), ["prog-skill"]);
    }

    #[tokio::test]
    async fn test_before_run_injects_code_skills() {
        let ready = ready_with(skill("prog-skill", "A code-defined skill.", "Body")).await;
        assert!(ready.prompt().contains("prog-skill"));
        assert_eq!(ready.tool_names(), ALL_TOOLS);
    }

    #[tokio::test]
    async fn test_before_run_empty_provider() {
        let nothing: [InlineSkill; 0] = [];
        let ready = ready(&SkillsProvider::new(nothing)).await;
        assert_eq!(ready.prompt, None);
        assert!(ready.tools.is_empty());
    }
}

mod test_skills_provider_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_code_skill_deduplication() {
        let first = skill("my-skill", "First.", "Body 1");
        let second = skill("my-skill", "Second.", "Body 2");
        let ready = ready(&SkillsProvider::new([first, second])).await;
        assert_eq!(ready.skills(), ["my-skill"]);
        assert!(ready.prompt().contains("First."));
    }

    #[tokio::test]
    async fn test_before_run_extends_tools_even_without_instructions() {
        let ready = ready_with(skill("my-skill", "A skill.", "Body")).await;
        assert_eq!(ready.tool_names(), ALL_TOOLS);
    }
}

mod test_skills_provider_factories {
    use agent_framework_skills::{LOAD_SKILL, READ_SKILL_RESOURCE, RUN_SKILL_SCRIPT};

    use super::*;

    #[tokio::test]
    async fn test_code_skills_with_scripts_creates_provider() {
        let ready = ready_with(my_skill().with_script(says("s1", "")).unwrap()).await;
        assert_eq!(ready.skills(), ["my-skill"]);
        assert!(ready.tool_names().contains(&"run_skill_script"));
    }

    #[tokio::test]
    async fn test_code_skills_no_scripts() {
        assert_eq!(ready_with(my_skill()).await.tool_names(), ALL_TOOLS);
    }

    /// The name says the opposite, but the tool is there for each skill.
    #[tokio::test]
    async fn test_no_scripts_no_tool() {
        let ready = ready_with(my_skill()).await;
        assert!(ready.tool_names().contains(&"run_skill_script"));
    }

    /// The name says the opposite, but the tool is there for each skill.
    #[tokio::test]
    async fn test_no_resources_no_read_skill_resource_tool() {
        let ready = ready_with(my_skill()).await;
        assert!(ready.tool_names().contains(&"read_skill_resource"));
    }

    #[tokio::test]
    async fn test_resources_present_includes_read_skill_resource_tool() {
        let skill = my_skill().with_resource(document("ref", "reference data"));
        let ready = ready_with(skill.unwrap()).await;
        assert!(ready.tool_names().contains(&"read_skill_resource"));
    }

    #[tokio::test]
    async fn test_tool_schema_args_description_mentions_key_format() {
        let ready = ready_with(my_skill().with_script(says("s1", "")).unwrap()).await;
        let schema = &ready.tool("run_skill_script").spec().parameters;
        let description = &schema["properties"]["args"]["description"];
        assert!(
            description
                .as_str()
                .unwrap()
                .contains("script implementation or configured runner")
        );
    }

    #[test]
    fn test_tool_name_constants() {
        assert_eq!(
            [LOAD_SKILL, READ_SKILL_RESOURCE, RUN_SKILL_SCRIPT],
            ALL_TOOLS
        );
    }
}

mod test_skills_provider_factory_methods {
    use super::*;

    #[test]
    fn test_init_with_skills_creates_provider() {
        assert_eq!(SkillsProvider::new([my_skill()]).id(), "agent_skills");
    }

    #[tokio::test]
    async fn test_init_with_skills_registers_skills() {
        let ready = ready_with(skill("test-skill", "Test", "Body")).await;
        assert_eq!(ready.skills(), ["test-skill"]);
    }

    #[tokio::test]
    async fn test_init_with_empty_list() {
        let nothing: [InlineSkill; 0] = [];
        let ready = ready(&SkillsProvider::new(nothing)).await;
        assert_eq!(ready.prompt, None);
    }

    /// A list of the program has no cache here, because reading it costs nothing.
    #[tokio::test]
    async fn test_init_with_skills_and_options() {
        let provider = SkillsProvider::new([my_skill()]).with_id("custom");
        assert_eq!(provider.id(), "custom");
        assert_eq!(ready(&provider).await.skills(), ["my-skill"]);
    }
}

mod test_skills_provider_constructor_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_single_skill_accepted() {
        let ready = ready_with(skill("test-skill", "Test", "Body")).await;
        assert_eq!(ready.skills(), ["test-skill"]);
    }
}
