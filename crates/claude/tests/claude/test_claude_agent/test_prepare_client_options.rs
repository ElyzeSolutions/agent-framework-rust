use agent_framework_claude::{ClaudeAgent, ClaudeClient, ClaudeOptions};
use agent_framework_core::{AgentExt, Environment};
use agent_framework_testkit::{Logs, in_time};
use serde_json::{Value, json};

use super::greet;
use crate::fake::{FakeClaude, options, turn};

/// The command line of the agent.
async fn arguments(
    set: impl FnOnce(
        agent_framework_claude::ClaudeAgentBuilder,
    ) -> agent_framework_claude::ClaudeAgentBuilder,
) -> (FakeClaude, Vec<String>) {
    let fake = FakeClaude::saying(turn("ok", "s-1"));
    in_time(set(fake.builder()).build().unwrap().run("Hi"))
        .await
        .unwrap();
    let arguments = fake.commands().remove(0).arguments;
    (fake, arguments)
}

fn has(arguments: &[String], expected: &str) -> bool {
    arguments.iter().any(|argument| argument == expected)
}

#[tokio::test]
async fn test_prepare_client_options_enables_verbatim_prompts_by_default() {
    let logs = Logs::start();
    let (fake, _) = arguments(|agent| agent).await;
    assert_eq!(fake.seen("user")[0]["client_composed"], true);
    assert!(!logs.warnings().concat().contains("verbatim_prompts"));
}

#[tokio::test]
async fn test_prepare_client_options_allows_verbatim_opt_out_with_warning() {
    let logs = Logs::start();
    let open = ClaudeOptions {
        verbatim_prompts: false,
        ..options()
    };
    let (fake, _) = arguments(|agent| agent.options(open)).await;
    assert_eq!(fake.seen("user")[0].get("client_composed"), None);
    assert!(
        logs.warnings()
            .concat()
            .contains("verbatim_prompts is disabled")
    );
}

#[test]
fn test_injected_client_warns_without_verbatim_prompts() {
    for (enabled, warns) in [(true, false), (false, true)] {
        let logs = Logs::start();
        let options = ClaudeOptions {
            verbatim_prompts: enabled,
            ..options()
        };
        ClaudeAgent::builder()
            .client(ClaudeClient::new(options))
            .build()
            .unwrap();
        assert_eq!(
            logs.warnings()
                .concat()
                .contains("does not set verbatim_prompts=True"),
            warns
        );
    }
}

#[tokio::test]
async fn test_prepare_client_options_with_settings() {
    let environment = Environment::empty()
        .with("CLAUDE_AGENT_MODEL", "opus")
        .with("CLAUDE_AGENT_MAX_TURNS", "15");
    let (_, arguments) = arguments(|agent| agent.environment(environment)).await;
    assert!(
        has(&arguments, "--model=opus") && has(&arguments, "--max-turns=15"),
        "{arguments:?}"
    );
}

#[tokio::test]
async fn test_prepare_client_options_preserves_explicit_zero_limits() {
    let environment = Environment::empty()
        .with("CLAUDE_AGENT_MAX_TURNS", "9")
        .with("CLAUDE_AGENT_MAX_BUDGET_USD", "9");
    let zero = ClaudeOptions {
        max_turns: Some(0),
        max_budget_usd: Some(0.0),
        ..options()
    };
    let agent = FakeClaude::default()
        .builder()
        .environment(environment.clone())
        .options(zero.clone());
    let agent = agent.build().unwrap();
    assert_eq!(agent.options().max_turns, Some(0));
    assert_eq!(agent.options().max_budget_usd, Some(0.0));
    let (_, arguments) = arguments(|agent| agent.environment(environment).options(zero)).await;
    assert!(has(&arguments, "--max-budget-usd=0"), "{arguments:?}");
}

#[tokio::test]
async fn test_prepare_client_options_with_instructions() {
    let (_, arguments) = arguments(|agent| agent.instructions("Be helpful")).await;
    assert!(has(&arguments, "--system-prompt=Be helpful"));
}

#[tokio::test]
async fn test_prepare_client_options_includes_custom_tools() {
    let (_, arguments) = arguments(|agent| agent.tools(greet())).await;
    let place = arguments
        .iter()
        .position(|argument| argument == "--mcp-config")
        .unwrap();
    let servers: Value = serde_json::from_str(&arguments[place + 1]).unwrap();
    let own = json!({ "type": "sdk", "name": "_agent_framework_tools" });
    assert_eq!(servers["mcpServers"]["_agent_framework_tools"], own);
}
