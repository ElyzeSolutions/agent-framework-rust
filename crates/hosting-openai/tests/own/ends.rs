//! Agents that never come, and agents that panic.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_hosting::{AgentState, RecentSessions};
use agent_framework_hosting_openai::conversations::{ConversationsServer, MemoryConversations};
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings};
use agent_framework_testkit::{Act, ActingAgent, text_updates};
use serde_json::{Value, json};

use crate::site::Site;

/// The function of the program never comes back, for example because it waits for another server.
fn missing_agent() -> AgentState {
    AgentState::from_factory_each_time("agent", std::future::pending::<Result<ActingAgent>>)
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
        let talks = talks.router(rule.clone(), limits);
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

fn broken() -> Result<ActingAgent> {
    panic!("secret of the factory")
}

fn panicking() -> Vec<(&'static str, AgentState)> {
    let updates = text_updates("msg-1", &["Half an"]);
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let late = Act::Gate(updates, gate, Box::new(Act::Panic));
    vec![
        (
            "in the factory",
            AgentState::from_factory_each_time("agent", || async { broken() }),
        ),
        (
            "at the start",
            AgentState::new(ActingAgent::new(Act::Panic)),
        ),
        ("in the text", AgentState::new(ActingAgent::new(late))),
    ]
}

/// The same end as after an error: one last event that says it, with the next number.
fn check_failed(events: &[Value], place: &str) {
    let last = events.last().unwrap();
    assert_eq!(last["type"], "response.failed", "{place}");
    let failed = |event: &&Value| event["type"] == "response.failed";
    assert_eq!(events.iter().filter(failed).count(), 1, "{place}");
    for (number, event) in events.iter().enumerate() {
        assert_eq!(event["sequence_number"], number, "{place}");
    }
    let answer = &last["response"];
    assert_eq!(answer["status"], "failed", "{place}");
    assert_eq!(answer["error"]["code"], "server_error", "{place}");
    assert!(!last.to_string().contains("secret"), "{last}");
}

#[tokio::test]
async fn a_panic_ends_a_stream_with_a_failure() {
    for (place, state) in panicking() {
        let server = ResponsesServer::new(state);
        let site = Site::new(|rule, limits| server.router(rule, limits));

        let body = json!({"input": "Hi", "stream": true});
        let events = site.post("/responses", &body).await.events();

        check_failed(&events, place);
        let id = events[0]["response"]["id"].as_str().unwrap();
        let kept = site.send("GET", &format!("/responses/{id}"), "").await;
        assert_eq!(kept.json(), events.last().unwrap()["response"], "{place}");
    }
}

#[tokio::test]
async fn a_panic_ends_the_events_of_the_background_with_a_failure() {
    for (place, state) in panicking() {
        let server = ResponsesServer::new(state);
        let site = Site::new(|rule, limits| server.router(rule, limits));

        let body = json!({"input": "Hi", "background": true, "stream": true});
        let events = site.post("/responses", &body).await.events();

        check_failed(&events, place);
        let path = format!(
            "/responses/{}",
            events[0]["response"]["id"].as_str().unwrap()
        );
        let kept = site.send("GET", &path, "").await.json();
        assert_eq!(kept, events.last().unwrap()["response"], "{place}");
        let again = site.send("GET", &format!("{path}?stream=true"), "").await;
        assert_eq!(again.events(), events, "{place}");
    }
}
