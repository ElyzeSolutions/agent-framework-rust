//! The text that the model gets when it loads a skill.

use agent_framework_skills::{InlineSkill, InlineSkillResource, InlineSkillScript};
use schemars::JsonSchema;
use serde::Deserialize;

use super::super::support::{content, document, my_skill, ready_with, said, says, skill};

/// The text of a skill, as the tool gives it.
async fn loaded(skill: InlineSkill) -> String {
    said(ready_with(skill).await.load("my-skill").await)
}

/// A script with one argument that is required and one that is not.
fn analyze() -> InlineSkillScript {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Search {
        query: String,
        #[serde(default)]
        limit: i64,
    }
    let script = InlineSkillScript::new("analyze", async |_: Search| "result").unwrap();
    script.with_description("Run analysis")
}

mod test_load_skill_formatting {
    use super::*;

    #[tokio::test]
    async fn test_code_skill_wraps_in_xml() {
        let text = loaded(skill("my-skill", "A skill.", "Do stuff.")).await;
        assert!(text.contains("<name>my-skill</name>"));
        assert!(text.contains("<description>A skill.</description>"));
        assert!(text.contains("<instructions>\nDo stuff.\n</instructions>"));
    }

    #[tokio::test]
    async fn test_code_skill_single_resource_no_description() {
        let skill = my_skill().with_resource(document("data", "val")).unwrap();
        let text = loaded(skill).await;
        assert!(text.contains("<resource name=\"data\"/>"));
        assert!(!text.contains("description="));
    }
}

mod test_create_resource_element {
    use super::*;

    /// The line of one resource in the text of its skill.
    async fn element(resource: InlineSkillResource) -> String {
        let skill = my_skill().with_resource(resource).unwrap();
        let text = content(&skill).await;
        let mut lines = text.lines().filter(|line| line.contains("<resource "));
        lines.next().unwrap().to_owned()
    }

    #[tokio::test]
    async fn test_name_only() {
        let line = element(document("my-ref", "data")).await;
        assert_eq!(line, "  <resource name=\"my-ref\"/>");
    }

    #[tokio::test]
    async fn test_with_description() {
        let resource = document("my-ref", "data").with_description("A reference.");
        assert_eq!(
            element(resource).await,
            "  <resource name=\"my-ref\" description=\"A reference.\"/>"
        );
    }

    #[tokio::test]
    async fn test_xml_escapes_name() {
        let line = element(document("ref\"special", "data")).await;
        assert_eq!(line, "  <resource name=\"ref&quot;special\"/>");
    }

    #[tokio::test]
    async fn test_xml_escapes_description() {
        let resource = document("ref", "data").with_description("Uses <tags> & \"quotes\"");
        let line = element(resource).await;
        assert!(line.contains("&lt;tags&gt;"));
        assert!(line.contains("&amp;"));
        assert!(line.contains("&quot;"));
    }
}

mod test_create_script_element {
    use super::*;

    #[tokio::test]
    async fn test_includes_parameters_for_code_script() {
        let text = content(&my_skill().with_script(analyze()).unwrap()).await;
        assert!(text.contains("<parameters_schema>"));
        assert!(text.contains("</parameters_schema>"));
        assert!(text.contains("\"query\""));
        assert!(!text.contains("&quot;"));
    }
}

mod test_load_skill_with_scripts {
    use super::*;

    #[tokio::test]
    async fn test_code_skill_includes_scripts_element() {
        let script = says("analyze", "").with_description("Run analysis");
        let text = loaded(my_skill().with_script(script).unwrap()).await;
        assert!(text.contains("<available_scripts>"));
        assert!(text.contains("name=\"analyze\""));
        assert!(text.contains("description=\"Run analysis\""));
    }

    #[tokio::test]
    async fn test_code_skill_emits_empty_scripts_element() {
        let text = loaded(my_skill()).await;
        assert!(text.contains("<available_scripts />"));
    }

    /// In Python this test is in a helper class by mistake, so it never runs there. Its rule is correct.
    #[tokio::test]
    async fn test_code_skill_scripts_element_contains_parameters() {
        let text = loaded(my_skill().with_script(analyze()).unwrap()).await;
        assert!(text.contains("<available_scripts>"));
        assert!(text.contains("name=\"analyze\""));
        assert!(text.contains("<parameters_schema>"));
        assert!(text.contains("\"query\""));
    }
}

mod test_inline_skill_content_caching {
    use std::sync::Arc;

    use super::*;

    #[tokio::test]
    async fn test_content_cached_after_first_access() {
        let skill = skill("test-skill", "Test", "Body");
        let first = content(&skill).await;
        assert!(Arc::ptr_eq(&first, &content(&skill).await));
        assert!(first.contains("<name>test-skill</name>"));
    }
}

mod test_skills_provider_code_skill {
    use super::*;

    #[tokio::test]
    async fn test_load_skill_returns_content() {
        let text = loaded(skill("my-skill", "A skill.", "Code-defined instructions.")).await;
        assert!(text.contains("<name>my-skill</name>"));
        assert!(text.contains("<description>A skill.</description>"));
        assert!(text.contains("<instructions>\nCode-defined instructions.\n</instructions>"));
        assert!(text.contains("<available_resources />"));
        assert!(text.contains("<available_scripts />"));
    }

    #[tokio::test]
    async fn test_load_skill_appends_resource_listing() {
        let first = document("ref-a", "a").with_description("First resource");
        let skill = skill("my-skill", "A skill.", "Do things.")
            .with_resource(first)
            .and_then(|skill| skill.with_resource(document("ref-b", "b")));
        let text = loaded(skill.unwrap()).await;
        assert!(text.contains("Do things."));
        assert!(text.contains("<available_resources>"));
        assert!(text.contains("<resource name=\"ref-a\" description=\"First resource\"/>"));
        assert!(text.contains("<resource name=\"ref-b\"/>"));
    }

    #[tokio::test]
    async fn test_load_skill_no_resources_no_listing() {
        let text = loaded(skill("my-skill", "A skill.", "Body only.")).await;
        assert!(text.contains("Body only."));
        assert!(text.contains("<available_resources />"));
    }
}

mod test_skills_provider_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_load_code_skill_xml_escapes_metadata() {
        let text = loaded(skill("my-skill", "Uses <tags> & \"quotes\"", "Body")).await;
        assert!(text.contains("&lt;tags&gt;"));
        assert!(text.contains("&amp;"));
    }
}

mod test_load_skills_merging {
    use agent_framework_skills::SkillFrontmatter;

    #[test]
    fn test_code_skill_with_invalid_name_raises() {
        let error = SkillFrontmatter::new("INVALID_NAME", "valid").unwrap_err();
        assert!(error.message().starts_with("Invalid skill name"));
    }
}
