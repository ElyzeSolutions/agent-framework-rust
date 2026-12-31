use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::rpc::{
    PermissionDecision, PermissionDecisionApproveForSession,
    PermissionDecisionApproveForSessionApproval, PermissionDecisionApproveForSessionApprovalRead,
    PermissionDecisionApproveOnce, PermissionDecisionUserNotAvailable,
};
use agent_framework_testkit::{Logs, in_time};
use serde_json::{Value, json};

use crate::common::{FakeCopilot, asks, idle, shell};

/// An answer for the session without a scope.
fn for_session() -> PermissionDecision {
    PermissionDecision::ApproveForSession(PermissionDecisionApproveForSession::default())
}

/// What Copilot gets when the function answers this question with this decision.
async fn normalize(request: &Value, decision: PermissionDecision) -> Value {
    let options = CopilotOptions::default()
        .with_permissions(move |_| std::future::ready(Ok(Some(decision.clone()))));
    answer(request, options).await
}

async fn answer(request: &Value, options: CopilotOptions) -> Value {
    let fake = FakeCopilot::saying([asks("1", request), idle()]);
    let agent = fake.builder().options(options).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    fake.answer("1")
}

/// The scope that the answer gets.
async fn scope(request: &Value) -> Value {
    let answer = normalize(request, for_session()).await;
    assert_eq!(answer["kind"], "approve-for-session");
    answer["approval"].clone()
}

fn write(can_offer: bool) -> Value {
    json!({
        "kind": "write",
        "canOfferSessionApproval": can_offer,
        "diff": "",
        "fileName": "a.txt",
        "intention": "write it",
    })
}

fn url(url: &str) -> Value {
    json!({ "kind": "url", "intention": "fetch", "url": url })
}

#[tokio::test]
async fn test_shell_request_derives_command_identifiers() {
    let scope = scope(&shell("c1", &["ls", "cat"])).await;
    assert_eq!(scope["kind"], "commands");
    assert_eq!(scope["commandIdentifiers"], json!(["ls", "cat"]));
}

#[tokio::test]
async fn test_normalized_shell_decision_serializes_with_command_identifiers() {
    let expected = json!({
        "kind": "approve-for-session",
        "approval": { "kind": "commands", "commandIdentifiers": ["ls"] },
    });
    assert_eq!(
        normalize(&shell("c1", &["ls"]), for_session()).await,
        expected
    );
}

#[test]
fn test_unnormalized_decision_is_missing_approval() {
    let plain = serde_json::to_value(for_session()).unwrap();
    assert_eq!(plain, json!({ "kind": "approve-for-session" }));
}

#[tokio::test]
async fn test_read_request_derives_read_approval() {
    let request = json!({ "kind": "read", "intention": "read it", "path": "/tmp/a.txt" });
    assert_eq!(scope(&request).await, json!({ "kind": "read" }));
}

#[tokio::test]
async fn test_write_request_derives_write_approval() {
    assert_eq!(scope(&write(true)).await, json!({ "kind": "write" }));
}

#[tokio::test]
async fn test_mcp_request_derives_server_and_tool() {
    let request = json!({
        "kind": "mcp",
        "readOnly": true,
        "serverName": "my-server",
        "toolName": "my-tool",
        "toolTitle": "My Tool",
        "args": {},
    });
    let expected = json!({ "kind": "mcp", "serverName": "my-server", "toolName": "my-tool" });
    assert_eq!(scope(&request).await, expected);
}

#[tokio::test]
async fn test_custom_tool_request_derives_tool_name() {
    let request = json!({
        "kind": "custom-tool",
        "toolDescription": "does a thing",
        "toolName": "my_tool",
        "args": {},
    });
    let expected = json!({ "kind": "custom-tool", "toolName": "my_tool" });
    assert_eq!(scope(&request).await, expected);
}

#[tokio::test]
async fn test_memory_request_derives_memory_approval() {
    let request = json!({ "kind": "memory", "fact": "the sky is blue" });
    assert_eq!(scope(&request).await, json!({ "kind": "memory" }));
}

#[tokio::test]
async fn test_extension_management_request_preserves_operation() {
    let request = json!({
        "kind": "extension-management",
        "operation": "enable",
        "extensionName": "my-ext",
    });
    let expected = json!({ "kind": "extension-management", "operation": "enable" });
    assert_eq!(scope(&request).await, expected);
}

#[tokio::test]
async fn test_url_request_without_explicit_domain_narrows_to_approve_once() {
    for address in [
        "http://example.com/a",
        "https://example.com/a",
        "http://example.com:80/a",
        "https://example.com:443/a",
        "https://example.com:8443/a",
        "http://127.0.0.1/a",
        "http://[::1]/a",
        "https://xn--bcher-kva.example/a",
        "https://example.com./a",
    ] {
        let answer = normalize(&url(address), for_session()).await;
        assert_eq!(answer, json!({ "kind": "approve-once" }), "{address}");
    }
}

#[tokio::test]
async fn test_malformed_url_falls_back_to_approve_once() {
    let answer = normalize(&url("not-a-url"), for_session()).await;
    assert_eq!(answer, json!({ "kind": "approve-once" }));
}

#[tokio::test]
async fn test_parser_ambiguous_url_falls_back_to_approve_once() {
    for between in ["\\", "\t", "\n", "\r"] {
        let address = format!("https://example.com{between}@evil.com/a");
        let answer = normalize(&url(&address), for_session()).await;
        assert_eq!(answer, json!({ "kind": "approve-once" }), "{address:?}");
    }
}

#[tokio::test]
async fn test_url_with_userinfo_falls_back_to_approve_once() {
    let logs = Logs::start();
    let request = url("https://user:pass@example.com/a");
    let answer = normalize(&request, for_session()).await;
    assert_eq!(answer, json!({ "kind": "approve-once" }));
    assert!(
        !logs
            .lines()
            .iter()
            .any(|(_, line)| line.contains("user:pass"))
    );
}

#[tokio::test]
async fn test_shell_request_that_cannot_offer_session_approval_narrows_to_approve_once() {
    let mut request = shell("c1", &["rm"]);
    request["canOfferSessionApproval"] = false.into();
    let answer = normalize(&request, for_session()).await;
    assert_eq!(answer, json!({ "kind": "approve-once" }));
}

#[tokio::test]
async fn test_write_request_that_cannot_offer_session_approval_narrows_to_approve_once() {
    let answer = normalize(&write(false), for_session()).await;
    assert_eq!(answer, json!({ "kind": "approve-once" }));
}

#[tokio::test]
async fn test_hook_request_without_session_approval_narrows_to_approve_once() {
    let request = json!({ "kind": "hook", "toolName": "t", "hookMessage": "nope", "toolArgs": {} });
    let answer = normalize(&request, for_session()).await;
    assert_eq!(answer, json!({ "kind": "approve-once" }));
}

#[tokio::test]
async fn test_fully_specified_approval_is_passed_through_untouched() {
    let read = PermissionDecisionApproveForSessionApprovalRead::default();
    let decision = PermissionDecisionApproveForSession {
        approval: Some(PermissionDecisionApproveForSessionApproval::Read(read)),
        ..Default::default()
    };
    let decision = PermissionDecision::ApproveForSession(decision);
    let answer = normalize(&shell("c1", &["ls"]), decision.clone()).await;
    assert_eq!(answer, serde_json::to_value(decision).unwrap());
}

#[tokio::test]
async fn test_explicit_domain_is_passed_through_untouched() {
    for domain in [
        "contoso.com",
        "http://example.com",
        "https://example.com:8443",
    ] {
        let decision = PermissionDecisionApproveForSession {
            domain: Some(domain.to_owned()),
            ..Default::default()
        };
        let decision = PermissionDecision::ApproveForSession(decision);
        let answer = normalize(&url("https://example.com/a"), decision).await;
        let expected = json!({ "kind": "approve-for-session", "domain": domain });
        assert_eq!(answer, expected);
    }
}

#[tokio::test]
async fn test_other_decision_kinds_are_passed_through_untouched() {
    let once = PermissionDecision::ApproveOnce(PermissionDecisionApproveOnce::default());
    let nobody = PermissionDecisionUserNotAvailable::default();
    for decision in [once, PermissionDecision::UserNotAvailable(nobody)] {
        let answer = normalize(&shell("c1", &["ls"]), decision.clone()).await;
        assert_eq!(answer, serde_json::to_value(decision).unwrap());
    }
}

#[tokio::test]
async fn test_async_handlers_are_supported() {
    let options = CopilotOptions::default().with_permissions(|_| async {
        tokio::task::yield_now().await;
        Ok(Some(for_session()))
    });
    let answer = answer(&shell("c1", &["ls"]), options).await;
    assert_eq!(answer["approval"]["commandIdentifiers"], json!(["ls"]));
}

/// The function knows the conversation of the question.
#[tokio::test]
async fn test_legacy_dict_permission_handlers_are_supported() {
    let seen = Arc::new(Mutex::new(None));
    let known = Arc::clone(&seen);
    let options = CopilotOptions::default().with_permissions(move |question| {
        *known.lock().unwrap() = Some(question.session_id.to_string());
        std::future::ready(Ok(Some(for_session())))
    });
    let fake = FakeCopilot::saying([asks("1", &shell("c1", &["ls"])), idle()]);
    let agent = fake.builder().options(options).build().unwrap();
    let session = Session::new();
    in_time(agent.run("Hi").session(&session)).await.unwrap();
    let known = seen.lock().unwrap().clone();
    assert!(known.is_some());
    assert_eq!(known.map(Value::from), session.service_id());
}

#[tokio::test]
async fn test_handler_exceptions_propagate() {
    let options = CopilotOptions::default().with_permissions(|_| {
        let error = Error::new(ErrorKind::Other, "handler exploded");
        std::future::ready(Err(error))
    });
    let answer = answer(&shell("c1", &["ls"]), options).await;
    assert_eq!(answer["kind"], "user-not-available");
}

#[tokio::test]
async fn test_agent_wires_the_normalizer_into_the_session() {
    // It is also so for a run that brings its own function.
    let options =
        CopilotOptions::default().with_permissions(|_| std::future::ready(Ok(Some(for_session()))));
    let fake = FakeCopilot::saying([asks("1", &shell("c1", &["ls"])), idle()]);
    in_time(fake.agent().run("Hi").value(options))
        .await
        .unwrap();
    let approval = &fake.answer("1")["approval"];
    assert_eq!(approval["commandIdentifiers"], json!(["ls"]));
}
