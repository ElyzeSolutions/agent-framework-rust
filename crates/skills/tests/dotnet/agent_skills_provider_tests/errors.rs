//! The model reads these texts and tries another name.

use agent_framework_skills::SkillsProvider;
use serde_json::json;

use crate::support::{call, resource, script, skill, text, turn};

const NO_SKILL_NAME: &str = "Error: Skill name cannot be empty.";
const NO_SKILL: &str = "Error: Skill 'non-existent' not found.";

/// The text for the model from a provider with one skill.
async fn say(tool: &str, arguments: serde_json::Value) -> String {
    let skill = skill("one-skill").with_resource(resource("config"));
    let skill = skill
        .unwrap()
        .with_script(script("scripts/run.py"))
        .unwrap();
    let turn = turn(&SkillsProvider::new([skill])).await;
    text(call(&turn, tool, arguments).await)
}

async fn load(skill: &str) -> String {
    say("load_skill", json!({"skill_name": skill})).await
}

async fn read(skill: &str, resource: &str) -> String {
    let arguments = json!({"skill_name": skill, "resource_name": resource});
    say("read_skill_resource", arguments).await
}

async fn run(skill: &str, script: &str) -> String {
    let arguments = json!({"skill_name": skill, "script_name": script});
    say("run_skill_script", arguments).await
}

#[tokio::test]
async fn load_skill_empty_skill_name_returns_error_async() {
    assert_eq!(load("").await, NO_SKILL_NAME);
}

#[tokio::test]
async fn load_skill_skill_not_found_returns_error_async() {
    assert_eq!(load("non-existent").await, NO_SKILL);
}

#[tokio::test]
async fn read_skill_resource_empty_skill_name_returns_error_async() {
    assert_eq!(read("", "config").await, NO_SKILL_NAME);
}

#[tokio::test]
async fn read_skill_resource_empty_resource_name_returns_error_async() {
    let expected = "Error: Resource name cannot be empty.";
    assert_eq!(read("one-skill", "").await, expected);
}

#[tokio::test]
async fn read_skill_resource_skill_not_found_returns_error_async() {
    assert_eq!(read("non-existent", "config").await, NO_SKILL);
}

#[tokio::test]
async fn read_skill_resource_resource_not_found_returns_error_async() {
    let expected = "Error: Resource 'missing' not found in skill 'one-skill'.";
    assert_eq!(read("one-skill", "missing").await, expected);
}

#[tokio::test]
async fn run_skill_script_empty_skill_name_returns_error_async() {
    assert_eq!(run("", "scripts/run.py").await, NO_SKILL_NAME);
}

#[tokio::test]
async fn run_skill_script_empty_script_name_returns_error_async() {
    let expected = "Error: Script name cannot be empty.";
    assert_eq!(run("one-skill", "").await, expected);
}

#[tokio::test]
async fn run_skill_script_skill_not_found_returns_error_async() {
    assert_eq!(run("non-existent", "scripts/run.py").await, NO_SKILL);
}

#[tokio::test]
async fn run_skill_script_script_not_found_returns_error_async() {
    let expected = "Error: Script 'scripts/missing.py' not found in skill 'one-skill'.";
    assert_eq!(run("one-skill", "scripts/missing.py").await, expected);
}
