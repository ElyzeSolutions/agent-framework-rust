//! `AgentInlineSkillTests`: a skill that changes after its first load, and the search for a resource.

use agent_framework_skills::{Skill, SkillResource, SkillScript};

use crate::support::{resource, script, skill};

#[tokio::test]
async fn content_resources_added_after_caching_are_not_included_async() {
    let mut skill = skill("my-skill");
    let before = skill.content().await.unwrap();
    skill.add_resource(resource("late-resource")).unwrap();
    assert_eq!(skill.content().await.unwrap(), before);
    assert!(!before.contains("late-resource"));
    assert!(skill.resource("late-resource").await.unwrap().is_some());
}

#[tokio::test]
async fn content_scripts_added_after_caching_are_not_included_async() {
    let mut skill = skill("my-skill");
    let before = skill.content().await.unwrap();
    skill.add_script(script("late-script")).unwrap();
    assert_eq!(skill.content().await.unwrap(), before);
    assert!(!before.contains("late-script"));
    let late = skill.script("late-script").await.unwrap();
    assert_eq!(late.unwrap().name(), "late-script");
}

#[tokio::test]
async fn get_resource_async_existing_name_returns_resource_async() {
    let mut skill = skill("my-skill");
    skill.add_resource(resource("r1")).unwrap();
    skill.add_resource(resource("r2")).unwrap();
    let found = skill.resource("r2").await.unwrap().unwrap();
    assert_eq!(found.name(), "r2");
}

#[tokio::test]
async fn get_resource_async_non_existing_name_returns_null_async() {
    let mut skill = skill("my-skill");
    skill.add_resource(resource("r1")).unwrap();
    assert!(skill.resource("missing").await.unwrap().is_none());
}
