//! What the command line has, and what cannot stand in it.

use agent_framework_claude::{ClaudeOptions, Skills, SystemPrompt, Thinking};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, ChatOptions};
use agent_framework_testkit::{in_time, tool};
use serde_json::json;

use crate::fake::{FakeClaude, options, turn};

async fn arguments(options: ClaudeOptions) -> agent_framework_core::types::Result<Vec<String>> {
    let fake = FakeClaude::saying(turn("ok", "s-1"));
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await?;
    Ok(fake.commands().remove(0).arguments)
}

#[tokio::test]
async fn each_setting_has_its_place() {
    let map = |value: serde_json::Value| value.as_object().unwrap().clone();
    let all = ClaudeOptions {
        fallback_model: Some("haiku".into()),
        system_prompt: Some(SystemPrompt::Preset {
            append: Some("-x".into()),
            exclude_dynamic_sections: Some(true),
        }),
        built_in_tools: Some(Vec::new()),
        allowed_tools: vec!["Bash(git log:*)".into()],
        disallowed_tools: vec!["Write".into()],
        mcp_servers: map(json!({ "docs": { "command": "docs" } })),
        strict_mcp_config: true,
        settings: Some(r#"{"sandbox": {"a": 1}}"#.into()),
        sandbox: Some(map(json!({ "enabled": true }))),
        add_dirs: vec!["/a b".into()],
        skills: Some(Skills::Named(vec!["pdf".into()])),
        thinking: Some(Thinking::Budget(1000)),
        effort: Some("high".into()),
        output_schema: Some(json!({ "type": "object" })),
        ..options()
    };
    let arguments = arguments(all).await.unwrap();
    for expected in [
        "--append-system-prompt=-x",
        "--tools=",
        "--allowedTools=Bash(git log:*),Skill(pdf)",
        "--disallowedTools=Write",
        "--fallback-model=haiku",
        "--strict-mcp-config",
        "--add-dir=/a b",
        "--setting-sources=user,project",
        "--max-thinking-tokens=1000",
        "--effort=high",
        r#"--json-schema={"type":"object"}"#,
        r#"{"sandbox":{"a":1,"enabled":true}}"#,
        r#"{"mcpServers":{"docs":{"command":"docs"}}}"#,
    ] {
        assert!(
            arguments.iter().any(|argument| argument == expected),
            "{expected}: {arguments:?}"
        );
    }
}

/// The settings of a folder can start programs, and the folder can come from another party.
#[tokio::test]
async fn the_settings_of_the_folder_count_only_when_the_program_says_so() {
    let list = |names: &[&str]| Some(names.iter().map(|&name| name.to_owned()).collect());
    for (given, expected) in [
        (None, "--setting-sources=user"),
        (list(&[]), "--setting-sources="),
        (list(&["user", "project"]), "--setting-sources=user,project"),
    ] {
        let options = ClaudeOptions {
            setting_sources: given,
            ..options()
        };
        let arguments = arguments(options).await.unwrap();
        let mut sent = arguments
            .iter()
            .filter(|one| one.starts_with("--setting-sources"));
        assert_eq!(sent.next().map(String::as_str), Some(expected));
        assert_eq!(sent.next(), None);
    }
}

#[tokio::test]
async fn a_setting_that_can_mean_more_is_an_error() {
    let named = |name: &str| Some(Skills::Named(vec![name.to_owned()]));
    for wrong in [
        ClaudeOptions {
            skills: named("a),Bash(*"),
            ..options()
        },
        ClaudeOptions {
            skills: named("*"),
            ..options()
        },
        ClaudeOptions {
            cli_path: Some("claude.cmd".into()),
            ..options()
        },
        ClaudeOptions {
            settings: Some("settings.json".into()),
            sandbox: Some(serde_json::Map::new()),
            ..options()
        },
    ] {
        assert_eq!(
            arguments(wrong).await.unwrap_err().kind(),
            ErrorKind::InvalidValue
        );
    }
}

#[tokio::test]
async fn a_tool_cannot_bring_its_own_rule() {
    let wrong = || tool("a,Bash", &[], |_| String::new());
    let fake = FakeClaude::default();
    assert_eq!(
        fake.builder().tools(wrong()).build().unwrap_err().kind(),
        ErrorKind::InvalidValue
    );
    let options = ChatOptions {
        tools: vec![wrong()],
        ..ChatOptions::default()
    };
    let error = in_time(fake.agent().run("Hi").options(options))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(fake.commands().len(), 0);
}

#[tokio::test]
async fn a_run_can_bring_tools() {
    let fake = FakeClaude::saying(turn("ok", "s-1"));
    let look = tool("look", &[], |_| String::new());
    in_time(fake.agent().run("Hi").tool(look)).await.unwrap();
    let expected = "--allowedTools=mcp___agent_framework_tools__look".to_owned();
    assert!(fake.commands()[0].arguments.contains(&expected));
}
