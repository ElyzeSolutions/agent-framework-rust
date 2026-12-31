use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::Agent;
use agent_framework_core::types::JsonMap;
use agent_framework_github_copilot::copilot_sdk::SystemMessageConfig;
use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgent};
use agent_framework_testkit::tool;

use super::{options_of, system_message};
use crate::common::FakeCopilot;

/// The mode and the text of the system message.
fn system(agent: &GitHubCopilotAgent) -> (String, String) {
    let message = agent.options().system_message.clone().unwrap();
    (message.mode.unwrap(), message.content.unwrap())
}

fn is(mode: &str, text: &str) -> (String, String) {
    (mode.to_owned(), text.to_owned())
}

#[tokio::test]
async fn test_init_with_client() {
    let client = FakeCopilot::usual().client("/work");
    let agent = GitHubCopilotAgent::builder()
        .client(client)
        .build()
        .unwrap();
    assert!(agent.client().is_some());
    assert!(agent.program().is_none());
    assert_ne!(agent.info().id.as_ref(), "");
}

#[test]
fn test_init_without_client() {
    let agent = FakeCopilot::usual().agent();
    assert!(agent.client().is_none());
    assert!(agent.program().is_some());
}

#[test]
fn test_init_with_default_options() {
    let agent = options_of(CopilotOptions {
        model: Some("claude-sonnet-4".into()),
        timeout: Some(Duration::from_mins(2)),
        ..CopilotOptions::default()
    });
    assert_eq!(agent.options().model.as_deref(), Some("claude-sonnet-4"));
    assert_eq!(agent.options().timeout, Some(Duration::from_mins(2)));
}

#[test]
fn test_init_with_tools() {
    let my_tool = tool("my_tool", &["arg"], |arguments: &JsonMap| {
        format!("Result: {}", arguments["arg"])
    });
    let agent = FakeCopilot::usual().builder().tools(vec![my_tool]);
    assert_eq!(agent.build().unwrap().tools().len(), 1);
}

#[test]
fn test_init_with_instructions_parameter() {
    let agent = FakeCopilot::usual()
        .builder()
        .instructions("You are a helpful assistant.");
    let agent = agent.build().unwrap();
    assert_eq!(system(&agent), is("append", "You are a helpful assistant."));
}

#[test]
fn test_init_with_system_message_in_default_options() {
    let agent = options_of(system_message("append", "You are a helpful assistant."));
    assert_eq!(system(&agent), is("append", "You are a helpful assistant."));
}

#[test]
fn test_init_with_system_message_replace_mode() {
    let agent = options_of(system_message("replace", "Custom system prompt."));
    assert_eq!(system(&agent), is("replace", "Custom system prompt."));
}

#[test]
fn test_instructions_parameter_takes_precedence_for_content() {
    let builder = FakeCopilot::usual()
        .builder()
        .instructions("Direct instructions")
        .options(system_message("replace", "Options system_message"));
    let agent = builder.build().unwrap();
    assert_eq!(system(&agent), is("replace", "Direct instructions"));
}

#[test]
fn test_instructions_parameter_defaults_to_append_mode() {
    let options = CopilotOptions {
        system_message: Some(SystemMessageConfig::new()),
        ..CopilotOptions::default()
    };
    for options in [CopilotOptions::default(), options] {
        let builder = FakeCopilot::usual()
            .builder()
            .instructions("Direct instructions")
            .options(options);
        let agent = builder.build().unwrap();
        assert_eq!(system(&agent), is("append", "Direct instructions"));
    }
}

/// The time limit is there too: in Rust it is a field of the options, and no key of a telemetry record.
#[test]
fn test_default_options_includes_model_for_telemetry() {
    let agent = options_of(CopilotOptions {
        model: Some("claude-sonnet-4-5".into()),
        timeout: Some(Duration::from_mins(2)),
        ..CopilotOptions::default()
    });
    assert_eq!(agent.options().model.as_deref(), Some("claude-sonnet-4-5"));
}

#[test]
fn test_default_options_without_model_configured() {
    let agent = FakeCopilot::usual().builder().instructions("Helper");
    let agent = agent.build().unwrap();
    assert_eq!(agent.options().model, None);
    assert_eq!(system(&agent), is("append", "Helper"));
}

#[test]
fn test_default_options_returns_independent_copy() {
    let agent = options_of(CopilotOptions {
        model: Some("gpt-5.1-mini".into()),
        ..CopilotOptions::default()
    });
    let mut copy = agent.options().clone();
    copy.model = Some("mutated".into());
    assert_eq!(agent.options().model.as_deref(), Some("gpt-5.1-mini"));
}

#[test]
fn test_init_stores_instruction_directories() {
    let folders = Some(vec![PathBuf::from("/my/instructions")]);
    let agent = options_of(CopilotOptions {
        instruction_directories: folders.clone(),
        ..CopilotOptions::default()
    });
    assert_eq!(agent.options().instruction_directories, folders);
}

#[test]
fn test_init_without_instruction_directories() {
    let agent = FakeCopilot::usual().agent();
    assert_eq!(agent.options().instruction_directories, None);
}

#[test]
fn test_init_stores_skill_directories() {
    let folders = Some(vec![PathBuf::from("/my/skills")]);
    let agent = options_of(CopilotOptions {
        skill_directories: folders.clone(),
        ..CopilotOptions::default()
    });
    assert_eq!(agent.options().skill_directories, folders);
}

#[test]
fn test_init_without_skill_directories() {
    let agent = FakeCopilot::usual().agent();
    assert_eq!(agent.options().skill_directories, None);
}

#[test]
fn test_init_stores_disabled_skills() {
    let names = Some(vec!["skill-a".to_owned()]);
    let agent = options_of(CopilotOptions {
        disabled_skills: names.clone(),
        ..CopilotOptions::default()
    });
    assert_eq!(agent.options().disabled_skills, names);
}

#[test]
fn test_init_without_disabled_skills() {
    let agent = FakeCopilot::usual().agent();
    assert_eq!(agent.options().disabled_skills, None);
}
