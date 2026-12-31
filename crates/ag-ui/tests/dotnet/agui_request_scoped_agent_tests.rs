//! `AGUIRequestScopedAgentTests`: who continues which conversation.

use std::sync::Arc;

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, Endpoint, MemorySnapshots, Refusal, RunContext,
};
use agent_framework_core::types::{AgentResponseUpdate, Content};
use http::StatusCode;
use serde_json::{Value, json};

use crate::support::{Acting, Answered, request, send_raw};

const KEY: &str = "x-test-isolation-key";

/// `TurnCountingAgent`: says how many runs its session had.
fn counting(name: &'static str) -> Acting {
    Acting::new(move |request, out| async move {
        let session = request.session.expect("a session");
        let turn = session.get::<Value>("turn")?;
        let turn = turn.map_or(1, |turn| turn.as_u64().unwrap() + 1);
        session.set("turn", json!(turn));
        let text = Content::text(format!("{name} turn {turn}"));
        out.send(AgentResponseUpdate::new(vec![text])).await;
        Ok(())
    })
}

/// An endpoint for this agent. The caller is in a header.
fn open(name: &'static str, store: &Arc<MemorySnapshots>) -> Endpoint {
    let options = AgUiOptions::new().shared_snapshots(Arc::<MemorySnapshots>::clone(store));
    let endpoint = Endpoint::builder(AgUiAgent::with_options(counting(name), options));
    let endpoint = endpoint.scope(|caller| async move {
        let key = caller
            .parts
            .headers
            .get(KEY)
            .and_then(|key| key.to_str().ok());
        let key = key.ok_or_else(|| Refusal::new(StatusCode::UNAUTHORIZED, "Unauthorized"))?;
        Ok(RunContext::scoped(key))
    });
    endpoint.build().unwrap()
}

async fn post(endpoint: &Endpoint, thread: &str, caller: &str) -> Answered {
    let body = json!({
        "threadId": thread,
        "messages": [{"id": "m1", "role": "user", "content": "hi"}],
        "tools": [],
        "context": [],
        "state": {},
    });
    let mut request = request(body.to_string());
    request.headers_mut().insert(KEY, caller.parse().unwrap());
    send_raw(endpoint, request).await
}

fn says(answer: &Answered, text: &str) {
    assert_eq!(answer.status, StatusCode::OK);
    assert!(answer.text.contains(text), "no '{text}' in {}", answer.text);
}

#[tokio::test]
async fn map_agui_server_with_scoped_isolation_key_provider_resolves_provider_from_request_scope_async()
 {
    let endpoint = open("assistant", &Arc::default());
    post(&endpoint, "thread-1", "alice").await;
    says(
        &post(&endpoint, "thread-1", "alice").await,
        "assistant turn 2",
    );
    says(
        &post(&endpoint, "thread-1", "bob").await,
        "assistant turn 1",
    );
}

#[tokio::test]
async fn map_agui_server_with_same_agent_mapped_by_name_and_instance_shares_conversation_async() {
    let store = Arc::default();
    let (chat, alias) = (open("assistant", &store), open("assistant", &store));
    says(&post(&chat, "thread-1", "alice").await, "assistant turn 1");
    says(&post(&alias, "thread-1", "alice").await, "assistant turn 2");
    says(&post(&chat, "thread-1", "alice").await, "assistant turn 3");
}

/// A program can make a new agent for each request. The conversation is in the store.
#[tokio::test]
async fn map_agui_server_with_agent_selector_persists_sessions_across_new_agent_instances_async() {
    let store = Arc::default();
    let first = post(&open("dynamic", &store), "thread-1", "alice").await;
    let second = post(&open("dynamic", &store), "thread-1", "alice").await;
    let other = post(&open("dynamic", &store), "thread-2", "alice").await;
    says(&first, "dynamic turn 1");
    says(&second, "dynamic turn 2");
    says(&other, "dynamic turn 1");
}
