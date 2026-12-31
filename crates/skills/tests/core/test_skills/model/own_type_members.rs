//! The resources and scripts of a skill with its own type. Python finds them through decorators; in Rust the type lists them.

mod test_class_skill_decorator_discovery {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use agent_framework_core::ToolContext;
    use agent_framework_skills::{
        InlineSkillResource, InlineSkillScript, Skill, SkillMembers, SkillResource, SkillScript,
        SkillsProvider,
    };
    use schemars::JsonSchema;
    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::super::super::support::{content, document, host, ready, run, said, says, skill};
    use super::super::own_type::{OwnSkill, minimal, multiply};

    #[derive(Deserialize, JsonSchema)]
    struct Number {
        value: i64,
    }

    /// One resource and one script.
    fn converter() -> OwnSkill {
        let mut skill = OwnSkill::new(
            "decorator-skill",
            "A decorator-discovered skill.",
            "Use this skill for decorator tests.",
        );
        let table = document("lookup-table", "| From | To | Factor |");
        skill.members.add_resource(table).unwrap();
        skill.members.add_script(multiply("convert")).unwrap();
        skill
    }

    /// The resource and the script use the state of the skill.
    fn with_state(multiplier: i64) -> SkillMembers {
        let mut members = SkillMembers::strict();
        let config = move |_| std::future::ready(format!("multiplier={multiplier}"));
        members
            .add_resource(InlineSkillResource::new("config", config).unwrap())
            .unwrap();
        let multiply = move |number: Number| std::future::ready(json!(number.value * multiplier));
        members
            .add_script(InlineSkillScript::new("multiply", multiply).unwrap())
            .unwrap();
        members
    }

    fn described() -> OwnSkill {
        let mut skill = OwnSkill::new("desc-skill", "Explicit desc.", "x");
        let resource = document("described-res", "data").with_description("A described resource.");
        skill.members.add_resource(resource).unwrap();
        let script = says("described-scr", "").with_description("A described script.");
        skill.members.add_script(script).unwrap();
        skill
    }

    #[test]
    fn test_discovers_resources() {
        let skill = converter();
        assert_eq!(skill.members.resources().len(), 1);
        assert_eq!(skill.members.resources()[0].name(), "lookup-table");
    }

    #[test]
    fn test_discovers_scripts() {
        let skill = converter();
        assert_eq!(skill.members.scripts().len(), 1);
        assert_eq!(skill.members.scripts()[0].name(), "convert");
    }

    #[test]
    fn test_resource_description_from_decorator() {
        assert_eq!(converter().members.resources()[0].description(), None);
    }

    #[test]
    fn test_script_description_from_decorator() {
        assert_eq!(converter().members.scripts()[0].description(), None);
    }

    #[tokio::test]
    async fn test_resource_reads() {
        let skill = converter();
        let resource = skill.members.resource("lookup-table").unwrap();
        let output = resource.read(ToolContext::default()).await;
        assert_eq!(said(output), "| From | To | Factor |");
    }

    #[tokio::test]
    async fn test_script_runs() {
        let script = converter().members.script("convert").unwrap();
        let output = run(&script, json!({"value": 10.0, "factor": 2.5})).await;
        let answer: Value = serde_json::from_str(&said(output)).unwrap();
        assert_eq!(answer["result"], 25.0);
    }

    /// The state of the skill is no argument, so the model does not see it.
    #[test]
    fn test_script_schema_excludes_self() {
        let members = with_state(2);
        let schema = members.scripts()[0].parameters_schema().unwrap();
        let names: Vec<_> = schema["properties"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["value"]);
    }

    #[tokio::test]
    async fn test_content_includes_discovered_resources() {
        let text = content(&converter()).await;
        assert!(text.contains("<available_resources>"));
        assert!(text.contains("name=\"lookup-table\""));
    }

    #[tokio::test]
    async fn test_content_includes_discovered_scripts() {
        let text = content(&converter()).await;
        assert!(text.contains("<available_scripts>"));
        assert!(text.contains("name=\"convert\""));
    }

    #[test]
    fn test_duplicate_resource_name_raises() {
        let mut members = SkillMembers::strict();
        members.add_resource(document("same-name", "a")).unwrap();
        let error = members.add_resource(document("same-name", "b"));
        let error = error.unwrap_err();
        assert!(
            error
                .message()
                .contains("already has a resource named 'same-name'")
        );
        assert_eq!(members.resources().len(), 1);
    }

    #[test]
    fn test_duplicate_script_name_raises() {
        let mut members = SkillMembers::strict();
        members.add_script(says("same-name", "a")).unwrap();
        let error = members.add_script(says("same-name", "b")).unwrap_err();
        assert!(
            error
                .message()
                .contains("already has a script named 'same-name'")
        );
        assert_eq!(members.scripts().len(), 1);
    }

    #[tokio::test]
    async fn test_self_access_resource() {
        let members = with_state(42);
        let output = members.resources()[0].read(ToolContext::default()).await;
        assert_eq!(said(output), "multiplier=42");
    }

    #[tokio::test]
    async fn test_self_access_script() {
        let members = with_state(3);
        let output = run(&members.scripts()[0], json!({"value": 7})).await;
        assert_eq!(said(output), "21");
    }

    #[test]
    fn test_no_decorators_yields_empty() {
        let skill = minimal();
        assert!(skill.members.resources().is_empty());
        assert!(skill.members.scripts().is_empty());
    }

    #[tokio::test]
    async fn test_provider_with_decorator_skill() {
        let skill: Arc<dyn Skill> = Arc::new(converter());
        let ready = ready(&SkillsProvider::new([skill])).await;
        assert_eq!(ready.skills(), ["decorator-skill"]);
    }

    #[test]
    fn test_explicit_resource_description_in_object() {
        let resource = described().members.resource("described-res").unwrap();
        assert_eq!(resource.description(), Some("A described resource."));
    }

    #[test]
    fn test_explicit_script_description_in_object() {
        let script = described().members.script("described-scr").unwrap();
        assert_eq!(script.description(), Some("A described script."));
    }

    #[tokio::test]
    async fn test_explicit_description_in_content_xml() {
        let text = content(&described()).await;
        assert!(text.contains("description=\"A described resource.\""));
        assert!(text.contains("description=\"A described script.\""));
    }

    /// A resource that counts its reads.
    fn counted(reads: &Arc<AtomicUsize>) -> InlineSkillResource {
        let reads = Arc::clone(reads);
        let count = move |_| {
            reads.fetch_add(1, Ordering::Relaxed);
            std::future::ready("counted")
        };
        InlineSkillResource::new("counted", count).unwrap()
    }

    #[tokio::test]
    async fn test_property_getter_not_called_during_discovery() {
        let reads = Arc::default();
        let mut skill = OwnSkill::new("callcount-skill", "Tracks calls.", "x");
        skill.members.add_resource(counted(&reads)).unwrap();
        content(&skill).await;
        assert!(skill.resource("counted").await.unwrap().is_some());
        assert_eq!(reads.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn test_property_getter_called_on_read() {
        let reads = Arc::default();
        let resource = counted(&reads);
        for expected in 1..=2 {
            resource.read(ToolContext::default()).await.unwrap();
            assert_eq!(reads.load(Ordering::Relaxed), expected);
        }
    }

    #[tokio::test]
    async fn test_script_receives_kwargs() {
        let echo = async |number: Number, context: ToolContext| {
            let key = context.values.json("custom_key").unwrap();
            format!("{}-{}", number.value, key.as_str().unwrap())
        };
        let script = InlineSkillScript::with_context("echo", echo).unwrap();
        let context = host(json!({"custom_key": "hello"}));
        let owner = skill("kwargs-skill", "Kwargs.", "x");
        let output = script.run(&owner, json!({"value": 5}), context).await;
        assert_eq!(said(output), "5-hello");
    }

    #[test]
    fn test_invalid_explicit_resource_name_raises() {
        let mut members = SkillMembers::strict();
        let error = members.add_resource(document("UPPER CASE!", "x"));
        let text = error.unwrap_err().message().to_owned();
        assert!(text.starts_with("Invalid resource name 'UPPER CASE!'"));
    }

    #[test]
    fn test_invalid_explicit_script_name_raises() {
        let mut members = SkillMembers::strict();
        let error = members.add_script(says("has spaces", "x")).unwrap_err();
        assert!(
            error
                .message()
                .starts_with("Invalid script name 'has spaces'")
        );
    }

    #[test]
    fn test_empty_explicit_name_raises() {
        let error = InlineSkillResource::text("", "x").unwrap_err();
        assert!(error.message().contains("name cannot be empty"));
    }

    /// The list is only for reading. A copy of it is another list.
    #[test]
    fn test_resources_copy_prevents_cache_mutation() {
        let skill = converter();
        let mut copy = skill.members.resources().to_vec();
        copy.clear();
        assert_eq!(skill.members.resources().len(), 1);
    }

    #[test]
    fn test_scripts_copy_prevents_cache_mutation() {
        let skill = converter();
        let mut copy = skill.members.scripts().to_vec();
        copy.clear();
        assert_eq!(skill.members.scripts().len(), 1);
    }
}
