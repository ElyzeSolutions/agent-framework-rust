use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, ChatOptions};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::fake::{FakeClaude, turn};

/// The changes that Claude Code gets for these options of a run.
async fn changes(options: ChatOptions) -> (Vec<Value>, Vec<Value>) {
    let fake = FakeClaude::saying(turn("ok", "s-1"));
    in_time(fake.agent().run("Hi").options(options))
        .await
        .unwrap();
    (
        fake.requests("set_model"),
        fake.requests("set_permission_mode"),
    )
}

fn extra(name: &str, value: &str) -> ChatOptions {
    ChatOptions {
        extra: [(name.to_owned(), value.into())].into_iter().collect(),
        ..ChatOptions::default()
    }
}

#[tokio::test]
async fn test_apply_runtime_model() {
    let options = ChatOptions {
        model: Some("opus".into()),
        ..ChatOptions::default()
    };
    let (models, modes) = changes(options).await;
    assert_eq!(models, [json!({ "subtype": "set_model", "model": "opus" })]);
    assert_eq!(modes.len(), 0);
}

#[tokio::test]
async fn test_apply_runtime_permission_mode() {
    let (models, modes) = changes(extra("permission_mode", "acceptEdits")).await;
    assert_eq!(models.len(), 0);
    assert_eq!(
        modes,
        [json!({ "subtype": "set_permission_mode", "mode": "acceptEdits" })]
    );
}

#[tokio::test]
async fn test_apply_runtime_options_none() {
    let (models, modes) = changes(ChatOptions::default()).await;
    assert_eq!((models.len(), modes.len()), (0, 0));
}

#[tokio::test]
async fn test_apply_runtime_on_function_approval_rejected() {
    let fake = FakeClaude::saying(turn("ok", "s-1"));
    let agent = fake.agent();
    let run = agent
        .run("Hi")
        .options(extra("on_function_approval", "always"));
    let error = in_time(run).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("on_function_approval"));
    assert_eq!(fake.commands().len(), 0);
}
