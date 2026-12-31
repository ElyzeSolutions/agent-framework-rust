//! Agents that never come.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_hosting::{AgentState, RecentSessions};
use agent_framework_hosting_openai::conversations::{ConversationsServer, MemoryConversations};
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings};
use agent_framework_testkit::ActingAgent;
use serde_json::json;

use crate::site::Site;

/// The function of the program never comes back, for example because it waits for another server.
fn missing_agent() -> AgentState {
    AgentState::from_factory_each_time("agent", || std::future::pending::<Result<ActingAgent>>())
}

#[tokio::test]
async fn an_answer_without_an_agent_can_be_cancelled_and_deleted() {
    let settings = ResponsesSettings {
        background: 1,
        ..ResponsesSettings::default()
    };
    let server = ResponsesServer::new(missing_agent()).settings(settings);
    let site = Site::new(|rule, limits| server.router(rule, limits));
    let body = json!({"input": "Hi", "background": true});

    let answer = site.post("/responses", &body).await.json();
    let path = format!("/responses/{}", answer["id"].as_str().unwrap());
    let end = site.post(&format!("{path}/cancel"), &json!({})).await;
    assert_eq!(end.json()["status"], "cancelled");

    // There is room for the next one.
    let answer = site.post("/responses", &body).await.json();
    let path = format!("/responses/{}", answer["id"].as_str().unwrap());
    assert_eq!(site.send("DELETE", &path, "").await.status, 200);
    assert_eq!(site.post("/responses", &body).await.status, 202);
}

/// The conversation is free again, so the agent of the next request can answer in it.
#[tokio::test]
async fn a_cancelled_answer_leaves_its_conversation() {
    let state = missing_agent().sessions(Arc::new(RecentSessions::default()));
    let store = Arc::new(MemoryConversations::default());
    let server = ResponsesServer::new(state.clone())
        .conversations(Arc::<MemoryConversations>::clone(&store));
    let talks = ConversationsServer::new(store);
    let site = Site::new(|rule, limits| {
        let talks = talks.router(rule.clone(), limits.clone());
        server.router(rule, limits).merge(talks)
    });
    let talk = site.post("/conversations", &json!({})).await.json();
    let body = json!({"input": "Hi", "background": true, "conversation": talk["id"]});

    let first = site.post("/responses", &body).await.json();
    let second = site.post("/responses", &body).await.json();
    for answer in [second, first] {
        let path = format!("/responses/{}/cancel", answer["id"].as_str().unwrap());
        let end = site.post(&path, &json!({})).await.json();
        assert_eq!(end["status"], "cancelled");
    }
    assert_eq!(state.busy_sessions(), 0);
}
