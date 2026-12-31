//! A message becomes a task.

use std::sync::Arc;

use agent_framework_a2a::protocol::AgentCapabilities;
use agent_framework_core::types::{Content, Role};
use agent_framework_foundry_hosting::{AgentSource, FoundryServer, MemoryStateStores};
use agent_framework_foundry_hosting_a2a::{A2AHost, HostedA2ARequest};
use agent_framework_testkit::{FakeClient, ScriptedAgent, say};
use serde_json::{Value, json};

use crate::support::tools::{agent, script};
use crate::support::{
    Caller, answer, beside, card_with, host, hosted, local, message, state, text,
};

#[tokio::test]
async fn test_agent_turn_completes_with_a_text_artifact_and_serves_the_card() {
    let caller = Caller::local(host(agent(&FakeClient::new([say("hello")]), Vec::new())));
    let card = tower::ServiceExt::oneshot(
        caller.router.clone(),
        http::Request::get("/a2a/.well-known/agent-card.json")
            .body(axum::body::Body::empty())
            .unwrap(),
    );
    let card = axum::body::to_bytes(card.await.unwrap().into_body(), 1 << 20).await;
    let card: Value = serde_json::from_slice(&card.unwrap()).unwrap();
    assert_eq!(card["name"], "agent");
    let task = caller.send(text("hi")).await;
    assert_eq!(state(&task), "TASK_STATE_COMPLETED");
    assert_eq!(answer(&task), ["hello"]);
}

#[tokio::test]
async fn test_context_keeps_the_agent_session_across_tasks() {
    let client = script([vec![Content::text("first")], vec![Content::text("second")]]);
    let host = host(agent(&client, Vec::new())).state(Arc::new(MemoryStateStores::new()));
    let caller = Caller::local(host);
    let first = caller.send(text("one")).await;
    let second = caller.send(beside(&first, text("two"))).await;
    assert_ne!(second["id"], first["id"]);
    assert_eq!(state(&second), "TASK_STATE_COMPLETED");
    let requests = client.requests();
    let messages = requests.last().unwrap().messages.visible();
    let of_user = messages.filter(|message| message.role == Role::USER);
    let of_user: Vec<String> = of_user.map(|message| message.text()).collect();
    assert_eq!(of_user, ["one", "two"]);
}

#[tokio::test]
async fn test_input_outside_the_card_modes_is_rejected() {
    let agent = ScriptedAgent::saying("unused");
    let caller = Caller::local(host(agent.clone()));
    let image = message(json!({"raw": "AAEC", "mediaType": "image/png"}));
    let (_, text) = caller.refused(image).await;
    assert!(
        text.contains("not included in the advertised modes"),
        "{text}"
    );
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_hosted_request_without_platform_identity_is_rejected() {
    let agent = ScriptedAgent::saying("unused");
    let host = host(agent.clone()).state(Arc::new(MemoryStateStores::new()));
    let caller = Caller::new(host, hosted());
    let (_, reason) = caller.refused(text("hi")).await;
    assert!(reason.contains("trusted user ID and call ID"), "{reason}");
    assert_eq!(agent.requests().len(), 0);
}

#[test]
fn test_card_rejects_unsupported_capabilities() {
    let push = AgentCapabilities {
        push_notifications: Some(true),
        ..AgentCapabilities::default()
    };
    let extended = AgentCapabilities {
        extended_agent_card: Some(true),
        ..AgentCapabilities::default()
    };
    for (capabilities, expected) in [
        (push, "push notifications"),
        (extended, "extended agent card"),
    ] {
        let source = AgentSource::from_factory(|_: Arc<HostedA2ARequest>| async {
            Ok(ScriptedAgent::saying("unused"))
        });
        let host = A2AHost::new(source, card_with(capabilities));
        let error = FoundryServer::from(local()).with(host).unwrap_err();
        assert!(error.message().contains(expected), "{error}");
    }
}
