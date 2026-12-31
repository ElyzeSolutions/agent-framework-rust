use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::AgentExt;
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk;
use agent_framework_github_copilot::copilot_sdk::hooks::{HookEvent, HookOutput, SessionHooks};
use agent_framework_testkit::in_time;
use async_trait::async_trait;
use serde_json::{Value, json};

use super::created;
use crate::common::{FakeCopilot, Step, idle, tool_names};

fn file_hooks(enable: bool) -> CopilotOptions {
    CopilotOptions {
        enable_file_hooks: Some(enable),
        ..CopilotOptions::default()
    }
}

fn has_file_hooks(options: &Value) -> bool {
    options["hooks"]["enableRepositoryHooks"].as_bool().unwrap()
}

#[tokio::test]
async fn test_arbitrary_option_forwarded_verbatim() {
    let options = CopilotOptions::default().with_session(|session| {
        session.inference.reasoning_effort = Some("high".into());
        session.inference.context_tier = Some("large".into());
    });
    let sent = created(options, CopilotOptions::default()).await;
    assert_eq!(sent["inference"]["reasoningEffort"], "high");
    assert_eq!(sent["inference"]["contextTier"], "large");
}

#[tokio::test]
async fn test_tools_from_default_options_are_honored() {
    let options = CopilotOptions::default().with_session(|session| {
        let passthrough = copilot_sdk::Tool::new("passthrough").with_description("A tool.");
        session.tools.definitions = Some(vec![passthrough]);
    });
    let sent = created(options, CopilotOptions::default()).await;
    assert_eq!(tool_names(&sent), ["passthrough"]);
}

#[derive(Default)]
struct Count(AtomicUsize);

#[async_trait]
impl SessionHooks for Count {
    async fn on_hook(&self, event: HookEvent) -> HookOutput {
        if matches!(event, HookEvent::PreToolUse { .. }) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        HookOutput::None
    }
}

#[tokio::test]
async fn test_caller_hooks_forwarded_verbatim() {
    let count = Arc::new(Count::default());
    let hooks = Arc::clone(&count);
    let options = CopilotOptions::default().with_session(move |session| {
        let hooks: Arc<dyn SessionHooks> = Arc::<Count>::clone(&hooks);
        session.hooks.handlers = Some(hooks);
    });
    let fake = FakeCopilot::saying([Step::Hook("bash", json!({})), idle().into()]);
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(fake.created()["hooks"]["hasHandlers"], true);
    assert_eq!(count.0.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn test_internal_keys_do_not_leak_to_create_session() {
    let count = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&count);
    let options = CopilotOptions {
        timeout: Some(Duration::from_secs(31)),
        working_directory: Some(PathBuf::from("/work")),
        ..CopilotOptions::default()
    };
    let options = options.with_pre_tool_use(move |_, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        async { None }
    });
    let fake = FakeCopilot::saying([Step::Hook("bash", json!({})), idle().into()]);
    in_time(fake.agent().run("hello").value(options))
        .await
        .unwrap();
    let mut sent = fake.created();
    // By chance, a new id can have the same digits.
    sent["sessionId"] = Value::Null;
    let sent = sent.to_string();
    for leaked in ["31", "imeout", "/fake/copilot", "reToolUse"] {
        assert!(!sent.contains(leaked), "{leaked}: {sent}");
    }
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn test_workspace_config_options_default_to_off() {
    let sent = created(CopilotOptions::default(), CopilotOptions::default()).await;
    assert!(!has_file_hooks(&sent));
    assert_eq!(sent["git"].get("enableHostGitOperations"), None);
}

#[tokio::test]
async fn test_workspace_config_options_honor_default_options() {
    let sent = created(file_hooks(true), CopilotOptions::default()).await;
    assert!(has_file_hooks(&sent));
}

#[tokio::test]
async fn test_workspace_config_options_honor_runtime_options() {
    let sent = created(file_hooks(true), file_hooks(false)).await;
    assert!(!has_file_hooks(&sent));
}
