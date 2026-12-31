use agent_framework_claude::{ClaudeAgent, ClaudeClient, ClaudeOptions, SystemPrompt};
use agent_framework_core::{Agent, AgentExt, Environment, Session};
use agent_framework_testkit::in_time;

use super::greet;
use crate::fake::{FakeClaude, Script, turn};

fn builder() -> agent_framework_claude::ClaudeAgentBuilder {
    FakeClaude::default().builder()
}

fn told(agent: &ClaudeAgent) -> Option<&str> {
    match &agent.options().system_prompt {
        Some(SystemPrompt::Text(text)) => Some(text),
        _ => None,
    }
}

#[test]
fn test_default_initialization() {
    let agent = builder().build().unwrap();
    assert_ne!(&*agent.info().id, "");
    assert_eq!(agent.info().name, None);
    assert_eq!(agent.info().description, None);
}

#[test]
fn test_with_name_and_description() {
    let agent = builder()
        .name("test-agent")
        .description("A test agent")
        .build()
        .unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("test-agent"));
    assert_eq!(agent.info().description.as_deref(), Some("A test agent"));
}

#[test]
fn test_with_instructions_parameter() {
    let agent = builder()
        .instructions("You are a helpful assistant.")
        .build()
        .unwrap();
    assert_eq!(told(&agent), Some("You are a helpful assistant."));
}

#[test]
fn test_with_system_prompt_in_options() {
    let options = ClaudeOptions {
        system_prompt: Some("You are a helpful assistant.".into()),
        ..ClaudeOptions::default()
    };
    let agent = builder().options(options).build().unwrap();
    assert_eq!(told(&agent), Some("You are a helpful assistant."));
}

#[test]
fn test_with_default_options() {
    let options = ClaudeOptions {
        model: Some("sonnet".into()),
        permission_mode: Some("default".into()),
        max_turns: Some(10),
        ..ClaudeOptions::default()
    };
    let agent = builder().options(options.clone()).build().unwrap();
    assert_eq!(*agent.options(), options);
}

#[test]
fn test_injected_client_ignores_invalid_environment() {
    for name in ["CLAUDE_AGENT_MAX_TURNS", "CLAUDE_AGENT_MAX_BUDGET_USD"] {
        let environment = Environment::empty().with(name, "not-a-number");
        let error = ClaudeAgent::builder()
            .environment(environment.clone())
            .build()
            .unwrap_err();
        assert!(error.to_string().contains(name), "{error}");

        let client = ClaudeClient::new(ClaudeOptions::default());
        let agent = ClaudeAgent::builder()
            .environment(environment)
            .client(client);
        assert!(agent.build().unwrap().client().is_some());
    }
}

#[tokio::test]
async fn test_injected_client_bypasses_settings_and_remains_caller_owned() {
    let fake = FakeClaude::default().then(Script::new([turn("Hello!", "s-1")]));
    let own = FakeClaude::default();
    let options = ClaudeOptions {
        cli_path: Some("/configured/claude".into()),
        model: Some("configured-model".into()),
        permission_mode: Some("default".into()),
        max_turns: Some(10),
        max_budget_usd: Some(5.0),
        ..ClaudeOptions::default()
    };
    let agent = ClaudeAgent::builder()
        .client(fake.client())
        .launcher(own.clone())
        .instructions("Follow the task instructions.")
        .built_in_tools(["Read"])
        .options(options)
        .env_file("/there/is/no/such.env");
    let agent = agent.build().unwrap();
    assert_eq!(told(&agent), Some("Follow the task instructions."));
    assert_eq!(
        agent.options().built_in_tools.as_deref(),
        Some(&["Read".to_owned()][..])
    );

    in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(own.commands().len(), 0);
    assert_eq!(fake.commands().len(), 1);
    assert_eq!(fake.commands()[0].program.to_str(), Some("/fake/claude"));
    assert_eq!((fake.living(), fake.asked_to_end()), (1, 0));
}

#[tokio::test]
async fn test_owned_client_settings_precedence() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("claude.env");
    std::fs::write(
        &file,
        "CLAUDE_AGENT_MODEL=file-model\nCLAUDE_AGENT_MAX_TURNS=12\n",
    )
    .unwrap();
    let environment = Environment::empty()
        .with("CLAUDE_AGENT_MODEL", "environment-model")
        .with("CLAUDE_AGENT_MAX_TURNS", "8")
        .with("CLAUDE_AGENT_MAX_BUDGET_USD", "1.25");
    let options = ClaudeOptions {
        model: Some("explicit-model".into()),
        ..crate::fake::options()
    };
    let fake = FakeClaude::saying(turn("Hello!", "s-1"));
    let agent = fake
        .builder()
        .environment(environment)
        .options(options)
        .env_file(file);
    let agent = agent.build().unwrap();
    in_time(agent.run("Hi").session(&Session::new()))
        .await
        .unwrap();

    let arguments = &fake.commands()[0].arguments;
    for expected in [
        "--model=explicit-model",
        "--max-turns=12",
        "--max-budget-usd=1.25",
    ] {
        assert!(
            arguments.iter().any(|argument| argument == expected),
            "{arguments:?}"
        );
    }
}

#[test]
fn test_with_function_tool() {
    let agent = builder().tools(vec![greet()]).build().unwrap();
    assert_eq!(agent.tools().len(), 1);
}

#[test]
fn test_with_single_tool() {
    let agent = builder().tools(greet()).build().unwrap();
    assert_eq!(agent.tools().len(), 1);
}

#[test]
fn test_with_builtin_tools() {
    let agent = builder()
        .built_in_tools(["Read", "Write", "Bash"])
        .build()
        .unwrap();
    let names = agent.options().built_in_tools.clone().unwrap();
    assert_eq!(names, ["Read", "Write", "Bash"]);
    assert_eq!(agent.tools().len(), 0);
}

#[test]
fn test_with_mixed_tools() {
    let agent = builder()
        .built_in_tools(["Read", "Bash"])
        .tools(greet())
        .build()
        .unwrap();
    let names = agent.options().built_in_tools.clone().unwrap();
    assert_eq!(names, ["Read", "Bash"]);
    assert_eq!(agent.tools().len(), 1);
}
