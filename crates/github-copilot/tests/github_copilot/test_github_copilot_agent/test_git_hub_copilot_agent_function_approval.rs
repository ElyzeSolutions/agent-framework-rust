use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::{AgentExt, Tool};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::hooks::{
    HookEvent, HookOutput, PreToolUseOutput, SessionHooks,
};
use agent_framework_testkit::{Logs, in_time, tool};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::common::{FakeCopilot, Step, idle, message, run};

fn dangerous() -> Tool {
    tool("dangerous", &["path"], |_| "deleted".to_owned()).needs_approval()
}

fn safe() -> Tool {
    tool("safe", &["x"], |_| "safe".to_owned())
}

/// A turn that calls the hook for this tool, in step 0.
fn hooked(name: &'static str) -> FakeCopilot {
    FakeCopilot::saying([Step::Hook(name, json!({})), idle().into()])
}

/// A hook that always says this.
fn hook(decision: Option<&str>) -> CopilotOptions {
    let decision = decision.map(str::to_owned);
    CopilotOptions::default().with_pre_tool_use(move |_, _| {
        let output = decision.clone().map(|decision| PreToolUseOutput {
            permission_decision: Some(decision),
            ..PreToolUseOutput::default()
        });
        std::future::ready(output)
    })
}

/// What the hook says about the tool, and the warnings.
async fn decision(
    name: &'static str,
    tool: Tool,
    options: CopilotOptions,
    of_run: Option<CopilotOptions>,
) -> (Value, Vec<String>) {
    let logs = Logs::start();
    let fake = hooked(name);
    let agent = fake.builder().tools(tool).options(options);
    let agent = agent.build().unwrap();
    let mut run = agent.run("hello");
    if let Some(options) = of_run {
        run = run.value(options);
    }
    in_time(run).await.unwrap();
    assert_eq!(fake.created()["hooks"]["hasHandlers"], true);
    (fake.answer("0")["output"].clone(), logs.warnings())
}

#[tokio::test]
async fn test_default_hook_asks_for_approval_required_tool() {
    let options = CopilotOptions::default;
    let (asked, _) = decision("dangerous", dangerous(), options(), None).await;
    let expected = json!({
        "permissionDecision": "ask",
        "permissionDecisionReason": "Tool 'dangerous' is marked as requiring approval (approval_mode='always_require').",
    });
    assert_eq!(asked, expected);

    let fake = hooked("safe");
    let agent = fake.builder().tools([dangerous(), safe()]);
    in_time(agent.build().unwrap().run("hello")).await.unwrap();
    assert_eq!(fake.answer("0")["output"].get("permissionDecision"), None);
}

#[tokio::test]
async fn test_no_hook_when_no_approval_required_tools() {
    let fake = FakeCopilot::usual();
    let agent = fake.builder().tools(safe()).build().unwrap();
    in_time(agent.run("hello")).await.unwrap();
    assert_ne!(fake.created()["hooks"]["hasHandlers"], true);
}

#[tokio::test]
async fn test_user_hook_takes_precedence_and_warns() {
    let options = hook(Some("allow"));
    let (said, warnings) = decision("dangerous", dangerous(), options, None).await;
    assert_eq!(said, json!({ "permissionDecision": "allow" }));
    assert!(warnings.iter().any(|text| text.contains("dangerous")));
}

#[tokio::test]
async fn test_user_hook_no_warning_without_approval_tools() {
    let (said, warnings) = decision("safe", safe(), hook(None), None).await;
    assert_eq!(said.get("permissionDecision"), None);
    assert_eq!(warnings.len(), 0, "{warnings:?}");
}

#[tokio::test]
async fn test_runtime_on_pre_tool_use_overrides_default_options() {
    let of_run = Some(hook(Some("deny")));
    let (said, _) = decision("dangerous", dangerous(), hook(None), of_run).await;
    assert_eq!(said, json!({ "permissionDecision": "deny" }));
}

/// Hooks for something else than the call of a tool.
#[derive(Default)]
struct PostToolUse(AtomicBool);

#[async_trait]
impl SessionHooks for PostToolUse {
    async fn on_hook(&self, event: HookEvent) -> HookOutput {
        self.0.store(true, Ordering::Relaxed);
        assert!(matches!(event, HookEvent::PreToolUse { .. }));
        HookOutput::None
    }
}

#[tokio::test]
async fn test_default_hook_forwarded_with_unrelated_hooks() {
    for is_streamed in [false, true] {
        let own = Arc::new(PostToolUse::default());
        let hooks = Arc::clone(&own);
        let options = CopilotOptions::default().with_session(move |session| {
            let hooks: Arc<dyn SessionHooks> = Arc::<PostToolUse>::clone(&hooks);
            session.hooks.handlers = Some(hooks);
        });
        let hook = Step::Hook("dangerous", json!({}));
        let fake = FakeCopilot::saying([hook, message("Done").into(), idle().into()]);
        let agent = fake.builder().tools(dangerous()).options(options);
        let agent = agent.build().unwrap();
        in_time(run(agent.run("hello"), is_streamed)).await.unwrap();
        assert!(own.0.load(Ordering::Relaxed));
        assert_eq!(fake.answer("0")["output"]["permissionDecision"], "ask");
    }
}
