use agent_framework_core::ToolContext;
use agent_framework_skills::{InlineSkillResource, Skill, SkillFrontmatter, SkillResource};

use super::super::support::{document, said, skill};

fn error(name: &str, description: &str) -> String {
    let error = SkillFrontmatter::new(name, description).unwrap_err();
    error.message().to_owned()
}

#[test]
fn test_basic_construction() {
    let skill = skill("my-skill", "A test skill.", "Instructions.");
    assert_eq!(skill.frontmatter().name(), "my-skill");
    assert_eq!(skill.frontmatter().description(), "A test skill.");
    assert_eq!(skill.instructions(), "Instructions.");
    assert!(skill.members().resources().is_empty());
}

#[test]
fn test_construction_with_static_resources() {
    let skill = skill("my-skill", "A test skill.", "Instructions.")
        .with_resource(document("ref", "Reference content"))
        .unwrap();
    let [resource] = skill.members().resources() else {
        panic!("one resource");
    };
    assert_eq!(resource.name(), "ref");
}

#[test]
fn test_empty_name_raises() {
    assert_eq!(error("", "A skill."), "Skill name cannot be empty.");
}

#[test]
fn test_invalid_name_raises() {
    assert!(error("Invalid-Name", "A skill.").starts_with("Invalid skill name"));
}

#[test]
fn test_name_starts_with_hyphen_raises() {
    assert!(error("-bad-name", "A skill.").starts_with("Invalid skill name"));
}

#[test]
fn test_name_with_consecutive_hyphens_raises() {
    assert!(error("consecutive--hyphens", "A skill.").starts_with("Invalid skill name"));
}

#[test]
fn test_name_too_long_raises() {
    assert!(error(&"a".repeat(65), "A skill.").starts_with("Invalid skill name"));
}

#[test]
fn test_empty_description_raises() {
    assert_eq!(error("my-skill", ""), "Skill description cannot be empty.");
}

#[test]
fn test_description_too_long_raises() {
    assert_eq!(
        error("my-skill", &"a".repeat(1025)),
        "Skill 'my-skill' has an invalid description: Must be 1024 characters or fewer."
    );
}

#[tokio::test]
async fn test_resource_decorator_bare() {
    let mut skill = skill("my-skill", "A skill.", "Body");
    let schema = async |_: ToolContext| "CREATE TABLE users (id INT)";
    skill
        .add_resource(InlineSkillResource::new("get_schema", schema).unwrap())
        .unwrap();
    let [resource] = skill.members().resources() else {
        panic!("one resource");
    };
    assert_eq!(resource.name(), "get_schema");
    assert_eq!(resource.description(), None);
    let output = resource.read(ToolContext::default()).await;
    assert_eq!(said(output), "CREATE TABLE users (id INT)");
}

#[test]
fn test_resource_decorator_with_args() {
    let mut skill = skill("my-skill", "A skill.", "Body");
    let resource = InlineSkillResource::new("custom-name", async |_| "data").unwrap();
    skill
        .add_resource(resource.with_description("Custom description"))
        .unwrap();
    let [resource] = skill.members().resources() else {
        panic!("one resource");
    };
    assert_eq!(resource.name(), "custom-name");
    assert_eq!(resource.description(), Some("Custom description"));
}

#[test]
fn test_multiple_resources() {
    let mut skill = skill("my-skill", "A skill.", "Body");
    skill.add_resource(document("resource_a", "A")).unwrap();
    skill.add_resource(document("resource_b", "B")).unwrap();
    let names: Vec<_> = skill
        .members()
        .resources()
        .iter()
        .map(SkillResource::name)
        .collect();
    assert_eq!(names, ["resource_a", "resource_b"]);
}

#[tokio::test]
async fn test_resource_decorator_async() {
    let mut skill = skill("my-skill", "A skill.", "Body");
    let resource = InlineSkillResource::new("get_async_data", async |_| {
        tokio::task::yield_now().await;
        "async data"
    });
    skill.add_resource(resource.unwrap()).unwrap();
    let [resource] = skill.members().resources() else {
        panic!("one resource");
    };
    assert_eq!(
        said(resource.read(ToolContext::default()).await),
        "async data"
    );
}
