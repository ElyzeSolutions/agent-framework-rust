use agent_framework_core::AgentExt;
use agent_framework_core::types::Result;
use agent_framework_github_copilot::copilot_sdk::rpc::{
    PermissionDecision, PermissionDecisionApproveOnce, PermissionDecisionDeniedInteractivelyByUser,
};
use agent_framework_github_copilot::{CopilotOptions, PermissionQuestion};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use super::options_of;
use crate::common::{FakeCopilot, asks, idle, shell};

/// Allows only some kinds.
fn allowing(kinds: &'static [&'static str]) -> CopilotOptions {
    CopilotOptions::default().with_permissions(move |question: PermissionQuestion| {
        let request = question.request();
        let decision = if kinds.contains(&request["kind"].as_str().unwrap()) {
            PermissionDecision::ApproveOnce(PermissionDecisionApproveOnce::default())
        } else {
            let denied = PermissionDecisionDeniedInteractivelyByUser::default();
            PermissionDecision::DeniedInteractivelyByUser(denied)
        };
        async move { Ok::<_, _>(Some(decision)) as Result<_> }
    })
}

/// The answers to a question about a command and one about a file.
async fn answers(options: CopilotOptions) -> [Value; 2] {
    let write = json!({
        "kind": "write",
        "canOfferSessionApproval": true,
        "diff": "",
        "fileName": "a.txt",
        "intention": "write it",
    });
    let fake = FakeCopilot::saying([asks("1", &shell("c1", &["ls"])), asks("2", &write), idle()]);
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(fake.created()["permissions"]["request"], true);
    ["1", "2"].map(|id| fake.answer(id)["kind"].clone())
}

#[tokio::test]
async fn test_deny_all_permissions_returns_user_not_available() {
    let answers = answers(CopilotOptions::default()).await;
    assert_eq!(answers, ["user-not-available", "user-not-available"]);
}

#[test]
fn test_no_permission_handler_when_not_provided() {
    let agent = options_of(CopilotOptions::default());
    assert!(agent.options().on_permission_request.is_none());
}

#[test]
fn test_permission_handler_set_when_provided() {
    let agent = options_of(allowing(&["shell"]));
    assert!(agent.options().on_permission_request.is_some());
}

#[tokio::test]
async fn test_session_config_includes_permission_handler() {
    let answers = answers(allowing(&["shell", "read"])).await;
    assert_eq!(answers, ["approve-once", "denied-interactively-by-user"]);
}

#[tokio::test]
async fn test_session_config_uses_deny_all_when_no_permission_handler_set() {
    // Without a function and without a session, nobody can say yes, and Copilot still gets an answer.
    let answers = answers(CopilotOptions::default()).await;
    assert!(answers.iter().all(|kind| kind != "approve-once"));
}
