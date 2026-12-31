//! A client cannot write what the server owns in the session.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, MemorySnapshots, RunContext};
use agent_framework_core::types::{AgentResponseUpdate, Content};

use crate::support::*;

const SECURITY: &str = "__agent_framework_fides_security__";

/// An agent that remembers the state of its session at the start of each run, and changes it.
fn watching(change: &Value) -> (Acting, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let change = object(change);
    let agent = Acting::new(move |request, out| {
        let session = request.session.unwrap();
        log.lock().unwrap().push(session.state().unwrap().into());
        for (key, value) in &change {
            session.set(key, value.clone());
        }
        async move {
            out.send(AgentResponseUpdate::new(vec![Content::text("Hi")]))
                .await;
            Ok(())
        }
    });
    (agent, seen)
}

/// What the session has when the client sends this state.
async fn arrives(state: &Value, options: AgUiOptions) -> Value {
    let (agent, seen) = watching(&json!({}));
    let mut input = user_in("frontend-thread", "Hello");
    input["state"] = state.clone();
    play(&AgUiAgent::with_options(agent, options), &input).await;
    let seen = seen.lock().unwrap();
    seen[0].clone()
}

#[tokio::test]
async fn test_stateless_snapshot_excludes_only_provider_service_session_state() {
    let (agent, seen) =
        watching(&json!({"provider_continuation": "provider-session", "private": "preserved"}));
    let store = Arc::new(MemorySnapshots::new());
    let options = AgUiOptions::new().shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let agent = AgUiAgent::with_options(agent.session_keys(&["provider_continuation"]), options);
    let mut input = user_in("frontend-thread", "Hello");
    input["state"] =
        json!({"provider_continuation": "client-injected", "client_value": "available"});

    play_as(&agent, &input, RunContext::scoped("test")).await;
    let first = kept(&*store, "test", "frontend-thread").await;
    play_as(&agent, &input, RunContext::scoped("test")).await;

    assert_eq!(first["session_state"], json!({"private": "preserved"}));
    assert_eq!(
        *seen.lock().unwrap(),
        [
            json!({"client_value": "available"}),
            json!({"private": "preserved", "client_value": "available"}),
        ]
    );
}

#[tokio::test]
async fn test_reserved_service_session_keys_protected_without_agent_declaration() {
    let state = json!({
        "foundry_hosted_agent_session_id": "victim-sandbox",
        "client_value": "available",
    });
    let session = arrives(&state, AgUiOptions::new()).await;
    assert_eq!(session, json!({"client_value": "available"}));
}

#[tokio::test]
async fn test_tool_approval_authority_is_recognized_by_shape_not_encoding() {
    let authority = [
        json!({"rules": [{"tool_name": "gated_tool"}]}),
        json!({"rules": [[["tool_name", "gated_tool"]]]}),
        json!({"rules": ["not-a-rule"]}),
        json!({"rules": [], "queued_approval_requests": [{}]}),
        json!({"queued_approval_requests": [{}]}),
        json!({"collected_approval_responses": [{}]}),
    ];
    for value in authority {
        let state = json!({"custom": value});
        assert_eq!(
            arrives(&state, AgUiOptions::new()).await,
            json!({}),
            "{state}"
        );
    }
    let harmless = [
        json!(null),
        json!("text"),
        json!(1),
        json!([]),
        json!({}),
        json!({"rules": []}),
        json!({"rules": null}),
        json!({"rules": "gated_tool"}),
        json!({"unrelated": [1]}),
    ];
    for value in harmless {
        let state = json!({"custom": value});
        assert_eq!(arrives(&state, AgUiOptions::new()).await, state);
    }
}

#[tokio::test]
async fn test_tool_approval_state_keys_find_server_state_whatever_the_source_id() {
    let known = json!({
        "custom_approvals": {"rules": []},
        "queued_only": {"queued_approval_requests": []},
        "state_object": {"rules": [{"tool_name": "gated_tool"}]},
    });
    let store = store_with(
        "test",
        "frontend-thread",
        &json!({"messages": [], "session_state": known}),
    )
    .await;
    let (agent, seen) = watching(&json!({}));
    let agent = AgUiAgent::with_options(agent, AgUiOptions::new().shared_snapshots(store));
    let mut input = user_in("frontend-thread", "Hello");
    input["state"] = json!({
        "custom_approvals": {"rules": "client"},
        "queued_only": "client",
        "state_object": {},
        "document": {"title": "synthetic"},
    });
    play_as(&agent, &input, RunContext::scoped("test")).await;

    let expected = joined(&[known, json!({"document": {"title": "synthetic"}})]);
    assert_eq!(*seen.lock().unwrap(), [expected]);
}

#[tokio::test]
async fn test_request_state_protected_keys_include_configured_standalone_fides_keys() {
    let mine = json!({"context_label": "client"});
    let state = json!({SECURITY: mine, "label_state": mine, "policy_state": mine, "own": 1});
    let options = AgUiOptions::new().protect(["label_state", "policy_state"]);
    assert_eq!(arrives(&state, options).await, json!({"own": 1}));
}

#[tokio::test]
async fn test_request_state_protected_keys_reserve_default_standalone_fides_key_without_discoverable_middleware()
 {
    let state = json!({SECURITY: {"context_label": "client"}, "own": 1});
    let session = arrives(&state, AgUiOptions::new()).await;
    assert_eq!(session, json!({"own": 1}));
}

#[tokio::test]
async fn test_standalone_fides_state_is_not_a_provider_service_session_key() {
    let labels = json!({
        SECURITY: {"context_label": "default"},
        "custom_state": {"context_label": "custom"},
    });
    let (agent, _) = watching(&labels);
    let store = Arc::new(MemorySnapshots::new());
    let options = AgUiOptions::new()
        .shared_snapshots(Arc::<MemorySnapshots>::clone(&store))
        .protect(["custom_state"]);
    let agent = AgUiAgent::with_options(agent, options);
    play_as(
        &agent,
        &user_in("thread", "Hello"),
        RunContext::scoped("test"),
    )
    .await;

    let kept = kept(&*store, "test", "thread").await;
    assert_eq!(kept["session_state"], labels);
}
