use std::path::PathBuf;

use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::rpc::{
    PermissionDecision, PermissionDecisionApproveOnce,
};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

use super::{created, existing, resumed, system_message};
use crate::common::{FakeCopilot, idle, stream, tool_names};

fn none() -> CopilotOptions {
    CopilotOptions::default()
}

fn paths(folders: &[&str]) -> Vec<PathBuf> {
    folders.iter().map(PathBuf::from).collect()
}

fn instructions(folders: &[&str]) -> CopilotOptions {
    CopilotOptions {
        instruction_directories: Some(paths(folders)),
        ..none()
    }
}

fn skills(folders: &[&str]) -> CopilotOptions {
    CopilotOptions {
        skill_directories: Some(paths(folders)),
        ..none()
    }
}

fn disabled(names: &[&str]) -> CopilotOptions {
    CopilotOptions {
        disabled_skills: Some(names.iter().map(|name| (*name).to_owned()).collect()),
        ..none()
    }
}

/// These settings of the conversation, or null.
fn instructions_of(options: &Value) -> &Value {
    &options["instructions"]["directories"]
}

fn skills_of(options: &Value) -> &Value {
    &options["skills"]["directories"]
}

fn disabled_of(options: &Value) -> &Value {
    &options["skills"]["disabledSkills"]
}

#[tokio::test]
async fn test_session_resumed_for_same_session() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    let session = Session::new();
    for input in ["Hello", "World"] {
        in_time(agent.run(input).session(&session)).await.unwrap();
    }
    assert_eq!(fake.resumed()["sessionId"], fake.created()["sessionId"]);
}

#[tokio::test]
async fn test_session_config_includes_model() {
    let options = CopilotOptions {
        model: Some("claude-sonnet-4".into()),
        ..none()
    };
    assert_eq!(created(options, none()).await["model"], "claude-sonnet-4");
}

#[tokio::test]
async fn test_session_config_includes_instructions() {
    let fake = FakeCopilot::usual();
    let agent = fake.builder().instructions("You are a helpful assistant.");
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    let expected = json!({ "mode": "append", "content": "You are a helpful assistant." });
    assert_eq!(fake.created()["systemMessage"], expected);
}

#[tokio::test]
async fn test_runtime_options_take_precedence_over_default() {
    let run = system_message("replace", "Runtime instructions");
    let options = created(system_message("append", "Default instructions"), run).await;
    let expected = json!({ "mode": "replace", "content": "Runtime instructions" });
    assert_eq!(options["systemMessage"], expected);
}

#[tokio::test]
async fn test_session_config_includes_streaming_flag() {
    let fake = FakeCopilot::saying([idle()]);
    in_time(stream(fake.agent().run("Hi"))).await.unwrap();
    assert_eq!(fake.created()["events"]["streaming"], true);
    assert_eq!(created(none(), none()).await["events"]["streaming"], false);
}

#[tokio::test]
async fn test_resume_session_with_existing_service_session_id() {
    resumed(none(), none()).await;
}

#[tokio::test]
async fn test_resume_session_includes_tools_and_permissions() {
    let fake = FakeCopilot::usual();
    let my_tool = tool("my_tool", &["arg"], |_| String::new());
    let permissions = none().with_permissions(async |_| {
        Ok(Some(PermissionDecision::ApproveOnce(
            PermissionDecisionApproveOnce::default(),
        )))
    });
    let builder = fake.builder().tools(vec![my_tool]).options(permissions);
    let agent = builder.build().unwrap();
    in_time(agent.run("Hi").session(&existing())).await.unwrap();
    let options = fake.resumed();
    assert_eq!(tool_names(&options), ["my_tool"]);
    assert_eq!(options["permissions"]["request"], true);
}

#[tokio::test]
async fn test_instruction_directories_passed_to_create_session() {
    let folders = ["/path/to/instructions", "/other/path"];
    let options = created(instructions(&folders), none()).await;
    assert_eq!(*instructions_of(&options), json!(folders));
}

#[tokio::test]
async fn test_instruction_directories_runtime_override() {
    let run = instructions(&["/runtime/path"]);
    let options = created(instructions(&["/default/path"]), run).await;
    assert_eq!(*instructions_of(&options), json!(["/runtime/path"]));
}

#[tokio::test]
async fn test_instruction_directories_none_when_not_specified() {
    assert!(instructions_of(&created(none(), none()).await).is_null());
}

#[tokio::test]
async fn test_instruction_directories_empty_list_clears_defaults() {
    let options = created(instructions(&["/default/path"]), instructions(&[])).await;
    assert_eq!(*instructions_of(&options), json!([]));
}

#[tokio::test]
async fn test_instruction_directories_override_on_resumed_session() {
    let run = instructions(&["/override/path"]);
    let options = resumed(instructions(&["/default/path"]), run).await;
    assert_eq!(*instructions_of(&options), json!(["/override/path"]));
}

#[tokio::test]
async fn test_skill_directories_passed_to_create_session() {
    let folders = ["/path/to/skills", "/other/skills"];
    let options = created(skills(&folders), none()).await;
    assert_eq!(*skills_of(&options), json!(folders));
}

#[tokio::test]
async fn test_skill_directories_runtime_override() {
    let options = created(skills(&["/default/skills"]), skills(&["/runtime/skills"])).await;
    assert_eq!(*skills_of(&options), json!(["/runtime/skills"]));
}

#[tokio::test]
async fn test_skill_directories_none_when_not_specified() {
    assert!(skills_of(&created(none(), none()).await).is_null());
}

#[tokio::test]
async fn test_skill_directories_empty_list_clears_defaults() {
    let options = created(skills(&["/default/skills"]), skills(&[])).await;
    assert_eq!(*skills_of(&options), json!([]));
}

#[tokio::test]
async fn test_skill_directories_override_on_resumed_session() {
    let options = resumed(skills(&["/default/skills"]), skills(&["/override/skills"])).await;
    assert_eq!(*skills_of(&options), json!(["/override/skills"]));
}

#[tokio::test]
async fn test_disabled_skills_passed_to_create_session() {
    let names = ["skill-a", "skill-b"];
    let options = created(disabled(&names), none()).await;
    assert_eq!(*disabled_of(&options), json!(names));
}

#[tokio::test]
async fn test_disabled_skills_runtime_override() {
    let options = created(disabled(&["default-skill"]), disabled(&["runtime-skill"])).await;
    assert_eq!(*disabled_of(&options), json!(["runtime-skill"]));
}

#[tokio::test]
async fn test_disabled_skills_none_when_not_specified() {
    assert!(disabled_of(&created(none(), none()).await).is_null());
}

#[tokio::test]
async fn test_disabled_skills_empty_list_clears_defaults() {
    let options = created(disabled(&["default-skill"]), disabled(&[])).await;
    assert_eq!(*disabled_of(&options), json!([]));
}

#[tokio::test]
async fn test_disabled_skills_override_on_resumed_session() {
    let options = resumed(disabled(&["default-skill"]), disabled(&["override-skill"])).await;
    assert_eq!(*disabled_of(&options), json!(["override-skill"]));
}
