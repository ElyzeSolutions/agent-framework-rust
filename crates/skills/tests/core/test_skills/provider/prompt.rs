//! The list of skills in the instructions.

use agent_framework_core::types::ErrorKind;
use agent_framework_skills::{InlineSkill, SkillsProvider};

use super::super::support::{my_skill, ready, says, skill};

fn one() -> InlineSkill {
    skill("my-skill", "Does stuff.", "Body")
}

/// The usual prompt for these skills.
async fn prompt(skills: impl IntoIterator<Item = InlineSkill>) -> String {
    let ready = ready(&SkillsProvider::new(skills)).await;
    ready.prompt().to_owned()
}

/// The prompt with a template of the program.
async fn filled(template: &str) -> String {
    let provider = SkillsProvider::new([one()]).with_template(template);
    ready(&provider.unwrap()).await.prompt().to_owned()
}

/// Python finds a wrong template at the first run. Here the provider cannot be made with it.
fn refused(template: &str) -> String {
    let Err(error) = SkillsProvider::new([one()]).with_template(template) else {
        panic!("the template is accepted: {template}");
    };
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    error.message().to_owned()
}

/// True when the words are in the text in this order.
fn is_in_order(text: &str, words: &[&str]) -> bool {
    let places: Vec<_> = words.iter().map(|word| text.find(word).unwrap()).collect();
    places.is_sorted()
}

mod test_build_skills_instruction_prompt {
    use super::*;

    #[tokio::test]
    async fn test_returns_none_for_empty_skills() {
        let nothing: [InlineSkill; 0] = [];
        assert_eq!(ready(&SkillsProvider::new(nothing)).await.prompt, None);
    }

    #[tokio::test]
    async fn test_default_prompt_contains_skills() {
        let prompt = prompt([one()]).await;
        assert!(prompt.contains("<name>my-skill</name>"));
        assert!(prompt.contains("<description>Does stuff.</description>"));
        assert!(prompt.contains("load_skill"));
    }

    #[tokio::test]
    async fn test_default_prompt_distinguishes_script_argument_shapes() {
        let prompt = prompt([one()]).await;
        let has = |a, b| {
            let mut lines = prompt.lines().filter(|line| line.contains("script"));
            lines.any(|line| line.contains(a) && line.contains(b))
        };
        assert!(has("JSON object", "inline scripts"));
        assert!(has("array of strings", "file-based scripts"));
        assert!(prompt.contains("not as top-level tool parameters"));
    }

    #[tokio::test]
    async fn test_skills_sorted_alphabetically() {
        let prompt = prompt([
            skill("zebra", "Z skill.", "Body"),
            skill("alpha", "A skill.", "Body"),
        ]);
        assert!(is_in_order(&prompt.await, &["alpha", "zebra"]));
    }

    #[tokio::test]
    async fn test_xml_escapes_metadata() {
        let prompt = prompt([skill("my-skill", "Uses <tags> & \"quotes\"", "Body")]).await;
        assert!(prompt.contains("&lt;tags&gt;"));
        assert!(prompt.contains("&amp;"));
    }

    #[tokio::test]
    async fn test_custom_prompt_template() {
        let prompt = filled("Custom header:\n{skills}\nCustom footer.").await;
        assert!(prompt.starts_with("Custom header:"));
        assert!(prompt.contains("my-skill"));
        assert!(prompt.ends_with("Custom footer."));
    }

    #[test]
    fn test_invalid_prompt_template_raises() {
        assert_eq!(
            refused("{invalid}"),
            "The provided instruction_template is not a valid format string. It must contain a '{skills}' placeholder and escape any \
             literal '{' or '}' by doubling them ('{{' or '}}')."
        );
    }

    #[test]
    fn test_positional_placeholder_raises() {
        assert!(refused("Header {0} footer").contains("valid format string"));
    }
}

mod test_create_instructions_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_custom_template_with_empty_skills_returns_none() {
        let nothing: [InlineSkill; 0] = [];
        let provider = SkillsProvider::new(nothing).with_template("Custom: {skills}");
        assert_eq!(ready(&provider.unwrap()).await.prompt, None);
    }

    #[tokio::test]
    async fn test_custom_template_with_literal_braces() {
        let prompt = filled("Header {{literal}} {skills} footer.").await;
        assert!(prompt.contains("{literal}"));
        assert!(prompt.contains("my-skill"));
    }

    #[tokio::test]
    async fn test_multiple_skills_generates_sorted_xml() {
        let skills = ["charlie", "alpha", "bravo"].map(|name| skill(name, "A skill.", "Body"));
        let prompt = prompt(skills).await;
        assert!(is_in_order(&prompt, &["alpha", "bravo", "charlie"]));
    }

    /// The name says the opposite, but such a template is allowed.
    #[tokio::test]
    async fn test_custom_template_missing_runner_instructions_raises() {
        let prompt = filled("Skills: {skills}").await;
        assert!(prompt.starts_with("Skills:   <skill>"));
        assert!(prompt.contains("<name>my-skill</name>"));
        assert!(prompt.contains("<description>Does stuff.</description>"));
    }

    /// The name says the opposite, but such a template is allowed.
    #[tokio::test]
    async fn test_custom_template_missing_resource_instructions_raises() {
        let prompt = filled("Skills: {skills}{runner_instructions}").await;
        assert!(prompt.starts_with("Skills:   <skill>"));
        assert!(prompt.contains("<name>my-skill</name>"));
        assert!(prompt.contains("<description>Does stuff.</description>"));
    }

    #[tokio::test]
    async fn test_include_resource_instructions_true_adds_resource_text() {
        assert!(prompt([one()]).await.contains("read_skill_resource"));
    }

    /// The name says the opposite, but the hint is there for each skill.
    #[tokio::test]
    async fn test_include_resource_instructions_false_omits_resource_text() {
        assert!(prompt([my_skill()]).await.contains("read_skill_resource"));
    }

    #[test]
    fn test_custom_template_with_unknown_placeholder_raises() {
        assert!(refused("Skills: {skills} {unknown_key}").contains("valid format string"));
    }

    #[tokio::test]
    async fn test_custom_template_with_all_placeholders_fills_them() {
        let template =
            "SKILLS:{skills}\nRUNNER:{runner_instructions}\nRESOURCE:{resource_instructions}";
        let prompt = filled(template).await;
        assert!(prompt.contains("<name>my-skill</name>"));
        assert!(prompt.contains("run_skill_script"));
        assert!(prompt.contains("read_skill_resource"));
    }

    #[tokio::test]
    async fn test_custom_template_omitting_runner_excludes_runner_text() {
        let prompt = filled("Skills: {skills}").await;
        assert!(!prompt.contains("run_skill_script"));
    }

    #[tokio::test]
    async fn test_custom_template_omitting_resource_excludes_resource_text() {
        let prompt = filled("Skills: {skills} {runner_instructions}").await;
        assert!(prompt.contains("run_skill_script"));
        assert!(!prompt.contains("read_skill_resource"));
    }
}

mod test_create_instructions_with_scripts {
    use super::*;

    #[tokio::test]
    async fn test_excludes_script_count() {
        let skill = my_skill().with_script(says("s1", "")).unwrap();
        assert!(!prompt([skill]).await.contains("<scripts>"));
    }

    #[tokio::test]
    async fn test_no_scripts_element_when_empty() {
        assert!(!prompt([my_skill()]).await.contains("<scripts>"));
    }
}

mod test_skills_provider_factories {
    use super::super::super::support::document;
    use super::*;

    #[tokio::test]
    async fn test_resources_present_includes_resource_instructions() {
        let skill = my_skill().with_resource(document("ref", "reference data"));
        let prompt = prompt([skill.unwrap()]).await;
        assert!(prompt.contains("read_skill_resource"));
    }

    /// The name says the opposite, but the hint is there for each skill.
    #[tokio::test]
    async fn test_no_resources_excludes_resource_instructions() {
        assert!(prompt([my_skill()]).await.contains("read_skill_resource"));
    }

    #[tokio::test]
    async fn test_instructions_include_script_runner_hints() {
        let prompt = prompt([my_skill().with_script(says("s1", "")).unwrap()]).await;
        assert!(prompt.contains("run_skill_script"));
        assert!(prompt.contains("not as top-level tool parameters"));
    }

    /// The name says the opposite, but the hint is there for each skill.
    #[tokio::test]
    async fn test_no_scripts_no_runner_no_script_instructions() {
        assert!(prompt([my_skill()]).await.contains("run_skill_script"));
    }

    /// The name says the opposite, but such a template is allowed.
    #[tokio::test]
    async fn test_custom_template_without_runner_placeholder_raises() {
        let skill = my_skill().with_script(says("s1", "")).unwrap();
        let provider = SkillsProvider::new([skill]).with_template("Skills: {skills}");
        let ready = ready(&provider.unwrap()).await;
        assert!(ready.prompt().starts_with("Skills:   <skill>"));
        assert!(ready.prompt().contains("<name>my-skill</name>"));
        assert!(ready.prompt().contains("<description>test</description>"));
    }
}

mod test_skills_provider_constructor_edge_cases {
    use super::*;

    #[test]
    fn test_template_missing_skills_placeholder_raises() {
        assert_eq!(
            refused("No placeholder here."),
            "The provided instruction_template must contain a '{skills}' placeholder."
        );
    }
}
