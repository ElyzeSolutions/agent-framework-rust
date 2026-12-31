//! Runs that end in another way than well.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::{Act, ActingAgent, Logs, in_time, text_updates};
use axum::body::Body;
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower_service::Service as _;

use crate::site::{Site, of_type, request, types};

fn site(agent: &ActingAgent) -> Site {
    Site::new(DevUi::new().entity(Entity::agent(agent.clone()).id("agent")))
}

fn order(input: &str) -> Value {
    json!({ "metadata": { "entity_id": "agent" }, "input": input, "stream": true })
}

/// Starts a run and gives its id and its body, which nobody has read.
async fn start(site: &Site) -> (String, Body) {
    let request = request("POST", "/v1/responses").header("content-type", "application/json");
    let request = request
        .body(Body::from(order("hello").to_string()))
        .unwrap();
    let answer = site.router().clone().call(request).await.unwrap();
    assert_eq!(answer.status(), 200);
    let id = answer.headers()["x-response-id"].to_str().unwrap();
    (id.to_owned(), answer.into_body())
}

#[tokio::test]
async fn a_run_stops_when_its_reader_goes_away() {
    let agent = ActingAgent::new(Act::Wait(text_updates("msg-1", &["one"])));
    let site = site(&agent);
    let (_, body) = start(&site).await;
    agent.until_open(1).await;
    drop(body);
    agent.until_open(0).await;
    in_time(async {
        while site.server.runner().active.running() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_stopped_run_ends_with_one_last_event() {
    let agent = ActingAgent::new(Act::Wait(text_updates("msg-1", &["one"])));
    let site = site(&agent);
    let (id, body) = start(&site).await;
    agent.until_open(1).await;
    let path = format!("/v1/responses/{id}/cancel");
    let reading = axum::body::to_bytes(body, usize::MAX);
    let nothing = json!({});
    let (body, cancelled) = tokio::join!(reading, site.post(&path, &nothing));
    assert_eq!(cancelled.json()["status"], "cancelled");
    assert_eq!(agent.open_runs(), 0);
    let text = String::from_utf8(body.unwrap().to_vec()).unwrap();
    assert!(text.ends_with("data: [DONE]\n\n"), "{text}");
    let last = text.matches("\"response.cancelled\"").count();
    assert_eq!(last, 1, "{text}");
    assert_eq!(
        site.post(&path, &json!({})).await.json()["status"],
        "already_completed"
    );
    let unknown = site.post("/v1/responses/resp_x/cancel", &json!({})).await;
    assert_eq!(unknown.json()["status"], "not_found");
}

/// The reader lost its connection after the second event. The numbers go on without a gap and without a second copy.
#[tokio::test]
async fn a_response_can_be_read_again_from_each_event() {
    let agent = ActingAgent::streaming(&["one", "two", "three"]);
    let site = site(&agent);
    let all = site.run("agent", json!("hello")).await;
    let id = all[0]["response"]["id"].as_str().unwrap();
    for start in [0, 2, all.len() - 1] {
        let path = format!("/v1/responses/{id}?stream=true&starting_after={start}");
        let rest = site.get(&path).await.events();
        assert_eq!(rest, all[start..], "{start}");
    }
    let path = format!("/v1/responses/{id}?stream=true&starting_after=99999");
    assert_eq!(site.get(&path).await.events(), Vec::<Value>::new());
    assert_eq!(site.get(&format!("/v1/responses/{id}")).await.status, 400);
    let unknown = site.get("/v1/responses/resp_x?stream=true").await;
    assert_eq!(unknown.status, 404);
    // Nobody ran the agent again.
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn two_runs_of_one_conversation_come_one_after_the_other() {
    let gate = Arc::new(Semaphore::new(0));
    let slow = Act::Gate(Vec::new(), Arc::clone(&gate), Box::new(Act::say("first")));
    let agent = ActingAgent::new(slow).then(Act::say("second"));
    let site = site(&agent);
    let id = site.conversation().await;
    let run = |input: &'static str| site.run_in("agent", json!(input), Some(&id));
    let watch = async {
        agent.until_open(1).await;
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        let begun = agent.requests().len();
        gate.add_permits(1);
        begun
    };
    let (first, second, begun) = tokio::join!(run("a"), run("b"), watch);
    assert_eq!(begun, 1);
    for events in [first, second] {
        assert_eq!(types(&events).last(), Some(&"response.completed"));
    }
}

/// The developer sees the whole error. The log has only its kind, because the text of an error can have a secret.
#[tokio::test]
async fn the_text_of_an_error_is_on_the_screen_and_not_in_the_log() {
    let logs = Logs::start();
    let error = Error::new(ErrorKind::ChatClientInvalidAuth, "wrong key sk-12345");
    let agent = ActingAgent::new(Act::Break(text_updates("msg-1", &["one"]), error));
    let site = site(&agent);
    let events = site.run("agent", json!("my private words")).await;
    let failed = of_type(&events, "response.failed");
    assert_eq!(failed.len(), 1);
    assert!(failed[0].to_string().contains("sk-12345"));
    let log = logs.texts().join("\n");
    assert!(log.contains("failed"), "{log}");
    for secret in ["sk-12345", "my private words"] {
        assert!(!log.contains(secret), "{log}");
    }
}

/// A person who only uses the agents gets no text of an error.
#[tokio::test]
async fn a_user_sees_that_a_run_failed_and_not_why() {
    let error = Error::new(ErrorKind::Agent, "wrong key sk-12345");
    let agent = ActingAgent::new(Act::Break(Vec::new(), error));
    let devui = DevUi::new().mode(agent_framework_devui::Mode::User);
    let site = Site::new(devui.entity(Entity::agent(agent).id("agent")));
    let events = site.run("agent", json!("hello")).await;
    assert_eq!(of_type(&events, "response.failed").len(), 1);
    assert!(!json!(events).to_string().contains("sk-12345"));
}

#[tokio::test]
async fn a_panic_of_an_agent_ends_only_its_run() {
    let agent = ActingAgent::new(Act::Panic).then(Act::say("ok"));
    let site = site(&agent);
    let broken = site.run("agent", json!("hello")).await;
    assert_eq!(types(&broken).last(), Some(&"response.failed"));
    let good = site.run("agent", json!("hello")).await;
    assert_eq!(types(&good).last(), Some(&"response.completed"));
    assert_eq!(site.server.runner().active.running(), 0);
}

#[tokio::test]
async fn the_end_of_the_server_stops_all_runs() {
    let agent = ActingAgent::new(Act::Wait(Vec::new()));
    let site = site(&agent);
    let (_, mut body) = start(&site).await;
    agent.until_open(1).await;
    site.server.close().await;
    agent.until_open(0).await;
    // The reader gets the end and does not wait for ever.
    in_time(async {
        let mut parts = std::mem::take(&mut body).into_data_stream();
        while let Some(part) = parts.next().await {
            part.unwrap();
        }
    })
    .await;
}
