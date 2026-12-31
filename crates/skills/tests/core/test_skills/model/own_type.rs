//! A skill of a type that the program writes. Python has the base class `ClassSkill` for it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_skills::{
    InlineSkillScript, Skill, SkillFrontmatter, SkillMembers, SkillResource, SkillScript,
    skill_text,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::support::{document, frontmatter};

/// A skill with a type of its own.
pub struct OwnSkill {
    pub facts: SkillFrontmatter,
    pub instructions: &'static str,
    pub members: SkillMembers,
    pub text: OnceLock<Arc<str>>,
    /// How many times the text was made.
    pub made: AtomicUsize,
}

impl OwnSkill {
    pub fn new(name: &str, description: &str, instructions: &'static str) -> Self {
        Self {
            facts: frontmatter(name, description),
            instructions,
            members: SkillMembers::strict(),
            text: OnceLock::new(),
            made: AtomicUsize::new(0),
        }
    }
}

impl Skill for OwnSkill {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.facts
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        let text = self.text.get_or_init(|| {
            self.made.fetch_add(1, Ordering::Relaxed);
            skill_text(&self.facts, self.instructions, &self.members).into()
        });
        Box::pin(std::future::ready(Ok(Arc::clone(text))))
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        Box::pin(std::future::ready(Ok(self.members.resource(name))))
    }

    fn script<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Option<Arc<dyn SkillScript>>>> {
        Box::pin(std::future::ready(Ok(self.members.script(name))))
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct Factors {
    value: f64,
    factor: f64,
}

/// Multiplies two numbers.
pub fn multiply(name: &str) -> InlineSkillScript {
    InlineSkillScript::new(
        name,
        async |factors: Factors| json!({"result": factors.value * factors.factor}),
    )
    .unwrap()
}

pub fn minimal() -> OwnSkill {
    OwnSkill::new("minimal-skill", "A minimal skill.", "Do minimal things.")
}

pub fn full() -> OwnSkill {
    let mut skill = OwnSkill::new(
        "full-skill",
        "A full skill.",
        "Use this skill for full tasks.",
    );
    let resource = document("test-resource", "Static resource content.");
    skill.members.add_resource(resource).unwrap();
    skill.members.add_script(multiply("test-script")).unwrap();
    skill
}

mod test_class_skill {
    use agent_framework_core::ToolContext;
    use agent_framework_skills::{InMemorySkillsSource, SkillsProvider, SkillsSource};

    use super::super::super::support::{asks, content, ready, run, said, skill};
    use super::*;

    #[test]
    fn test_minimal_skill_has_no_resources() {
        assert!(minimal().members.resources().is_empty());
    }

    #[test]
    fn test_minimal_skill_has_no_scripts() {
        assert!(minimal().members.scripts().is_empty());
    }

    #[tokio::test]
    async fn test_minimal_skill_content_contains_name() {
        assert!(
            content(&minimal())
                .await
                .contains("<name>minimal-skill</name>")
        );
    }

    #[tokio::test]
    async fn test_minimal_skill_content_contains_description() {
        let expected = "<description>A minimal skill.</description>";
        assert!(content(&minimal()).await.contains(expected));
    }

    #[tokio::test]
    async fn test_minimal_skill_content_contains_instructions() {
        assert!(content(&minimal()).await.contains("Do minimal things."));
    }

    #[tokio::test]
    async fn test_minimal_skill_content_emits_empty_resources_element() {
        assert!(
            content(&minimal())
                .await
                .contains("<available_resources />")
        );
    }

    #[tokio::test]
    async fn test_minimal_skill_content_emits_empty_scripts_element() {
        assert!(content(&minimal()).await.contains("<available_scripts />"));
    }

    #[test]
    fn test_full_skill_has_resources() {
        let skill = full();
        let [resource] = skill.members.resources() else {
            panic!("one resource");
        };
        assert_eq!(resource.name(), "test-resource");
    }

    #[test]
    fn test_full_skill_has_scripts() {
        let skill = full();
        let [script] = skill.members.scripts() else {
            panic!("one script");
        };
        assert_eq!(script.name(), "test-script");
    }

    #[tokio::test]
    async fn test_full_skill_content_contains_resources() {
        let text = content(&full()).await;
        assert!(text.contains("<available_resources>"));
        assert!(text.contains("name=\"test-resource\""));
    }

    #[tokio::test]
    async fn test_full_skill_content_contains_scripts() {
        let text = content(&full()).await;
        assert!(text.contains("<available_scripts>"));
        assert!(text.contains("name=\"test-script\""));
    }

    #[tokio::test]
    async fn test_content_is_cached() {
        let skill = minimal();
        let first = content(&skill).await;
        assert!(Arc::ptr_eq(&first, &content(&skill).await));
        assert_eq!(skill.made.load(Ordering::Relaxed), 1);
    }

    /// A member is made one time. Each question gives the same one.
    #[tokio::test]
    async fn test_resources_are_lazy_cached() {
        let skill = full();
        let first = skill.resource("test-resource").await.unwrap().unwrap();
        let second = skill.resource("test-resource").await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[tokio::test]
    async fn test_scripts_are_lazy_cached() {
        let skill = full();
        let first = skill.script("test-script").await.unwrap().unwrap();
        let second = skill.script("test-script").await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn test_script_has_parameters_schema() {
        let skill = full();
        let schema = skill.members.scripts()[0].parameters_schema().unwrap();
        assert!(schema["properties"]["value"].is_object());
        assert!(schema["properties"]["factor"].is_object());
    }

    /// A provider with a skill of its own type.
    fn provider(skill: OwnSkill) -> SkillsProvider {
        SkillsProvider::new([Arc::new(skill) as Arc<dyn Skill>])
    }

    #[tokio::test]
    async fn test_provider_with_class_skill() {
        assert_eq!(ready(&provider(full())).await.skills(), ["full-skill"]);
    }

    #[tokio::test]
    async fn test_provider_loads_class_skill_content() {
        let text = said(ready(&provider(full())).await.load("full-skill").await);
        assert!(text.contains("Use this skill for full tasks."));
        assert!(text.contains("<available_resources>"));
        assert!(text.contains("<available_scripts>"));
    }

    #[tokio::test]
    async fn test_in_memory_source_with_class_skill() {
        let source = InMemorySkillsSource::new([Arc::new(minimal()) as Arc<dyn Skill>]);
        let skills = source.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].frontmatter().name(), "minimal-skill");
    }

    #[tokio::test]
    async fn test_mixed_inline_and_class_skills() {
        let inline = skill("inline-skill", "Inline", "inline body");
        let skills: [Arc<dyn Skill>; 2] = [inline.into(), Arc::new(minimal())];
        let ready = ready(&SkillsProvider::new(skills)).await;
        assert_eq!(ready.skills(), ["inline-skill", "minimal-skill"]);
    }

    #[tokio::test]
    async fn test_class_skill_script_runs() {
        let skill = full();
        let arguments = json!({"value": 10.0, "factor": 2.5});
        let output = run(&skill.members.scripts()[0], arguments).await;
        let answer: Value = serde_json::from_str(&said(output)).unwrap();
        assert_eq!(answer["result"], 25.0);
    }

    #[tokio::test]
    async fn test_class_skill_resource_reads() {
        let skill = full();
        let resource = &skill.members.resources()[0];
        let output = resource.read(ToolContext::default()).await;
        assert_eq!(said(output), "Static resource content.");
    }
}
