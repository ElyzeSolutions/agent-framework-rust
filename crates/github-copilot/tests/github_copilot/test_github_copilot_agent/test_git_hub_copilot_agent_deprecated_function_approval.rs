use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentExt, ChatOptions, Tool};
use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgent};
use agent_framework_testkit::{in_time, tool};
use serde_json::{Value, json};

use crate::common::{FakeCopilot, calls, idle, run};

fn dangerous() -> Tool {
    let answer = |arguments: &_| format!("deleted {}", Value::from(<_>::clone(arguments))["path"]);
    tool("dangerous", &["path"], answer).needs_approval()
}

/// An agent whose function always says this.
fn deciding(fake: &FakeCopilot, tool: Tool, decision: bool) -> GitHubCopilotAgent {
    let agent = fake.builder().tools(tool);
    let agent = agent.on_function_approval(move |_| std::future::ready(Ok(decision)));
    agent.build().unwrap()
}

/// What Copilot hears about a call.
async fn called(tool: Tool, decision: bool) -> Value {
    let call = calls("1", "dangerous", &json!({ "path": "/critical" }));
    let fake = FakeCopilot::saying([call, idle()]);
    let agent = deciding(&fake, tool, decision);
    in_time(agent.run("Hi")).await.unwrap();
    fake.answer("1")
}

fn hook() -> CopilotOptions {
    CopilotOptions::default().with_pre_tool_use(|_, _| std::future::ready(None))
}

#[tokio::test]
async fn test_handler_denies_when_callback_returns_false() {
    let tool = dangerous();
    let result = called(tool.clone(), false).await;
    assert_eq!(tool.call_count(), 0);
    assert_eq!(result["resultType"], "failure");
    assert_eq!(result["error"], "approval_denied");
}

#[tokio::test]
async fn test_handler_executes_when_callback_returns_true() {
    let result = called(dangerous(), true).await;
    assert_eq!(result["resultType"], "success");
    assert_eq!(result["textResultForLlm"], "deleted \"/critical\"");
}

#[tokio::test]
async fn test_default_hook_not_installed_when_callback_set() {
    let fake = FakeCopilot::usual();
    let agent = deciding(&fake, dangerous(), true);
    in_time(agent.run("Hi")).await.unwrap();
    assert_ne!(fake.created()["hooks"]["hasHandlers"], true);
}

#[test]
fn test_both_options_in_default_options_raises() {
    let agent = FakeCopilot::usual().builder().options(hook());
    let agent = agent.on_function_approval(|_| std::future::ready(Ok(false)));
    let error = agent.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("cannot both be set"));
}

/// The error of a run with a hook, on an agent with the old function.
async fn hook_at_runtime(is_streamed: bool) -> Error {
    let agent = deciding(&FakeCopilot::usual(), dangerous(), false);
    let run = run(agent.run("hello").value(hook()), is_streamed);
    in_time(run).await.unwrap_err()
}

#[tokio::test]
async fn test_runtime_on_pre_tool_use_with_deprecated_callback_raises() {
    let error = hook_at_runtime(false).await;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "cannot be combined with the deprecated on_function_approval";
    assert!(error.message().contains(text));
}

#[tokio::test]
async fn test_runtime_on_pre_tool_use_with_deprecated_callback_raises_streaming() {
    let error = hook_at_runtime(true).await;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "cannot be combined with the deprecated on_function_approval";
    assert!(error.message().contains(text));
}

async fn callback_at_runtime(is_streamed: bool) -> Error {
    let fake = FakeCopilot::usual();
    let mut options = ChatOptions::default();
    let name = "on_function_approval".to_owned();
    options.extra.insert(name, true.into());
    let agent = fake.agent();
    let run = run(agent.run("hello").options(options), is_streamed);
    let error = in_time(run).await.unwrap_err();
    assert_eq!(fake.commands().len(), 0);
    error
}

#[tokio::test]
async fn test_runtime_on_function_approval_rejected() {
    let error = callback_at_runtime(false).await;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("on_function_approval"));
}

#[tokio::test]
async fn test_runtime_on_function_approval_rejected_streaming() {
    let error = callback_at_runtime(true).await;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("on_function_approval"));
}
