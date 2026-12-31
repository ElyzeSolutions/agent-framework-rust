//! Work in the background, and callers who stop it or go away.

use agent_framework_foundry_hosting::RequestContext;
use agent_framework_testkit::{Act, ActingAgent};
use serde_json::{Value, json};

use super::agents::model_flow;
use super::recovery::start;
use crate::support::flows::{FlowCaller, Flows, texts};
use crate::support::graphs::{Steps, counted, progress};
use crate::support::{Reader, agent, read};

#[tokio::test]
async fn test_real_sdk_background_polling_pairs_each_step_and_usage() {
    let steps = Steps::new();
    let own = steps.clone();
    let caller = counted(move || progress(&own)).caller();
    let id = start(&caller, "2").await;
    steps.started.seen().await;
    steps.release.set();
    let answer = caller.0.until_done(&id).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(texts(&answer), ["2", "1", "0"]);
    assert_eq!(answer["usage"]["total_tokens"], 6);
    assert!(steps.stopped.is_set());
}

async fn cancel(caller: &FlowCaller, id: &str) -> Value {
    let path = format!("/responses/{id}/cancel");
    let answer = read(caller.0.ask("POST", &path, "").await).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    caller.0.until_done(id).await
}

#[tokio::test]
async fn test_real_sdk_background_cancel_drains_suspended_executor_and_blocks_claim() {
    let steps = Steps::new();
    let own = steps.clone();
    let flows = counted(move || progress(&own));
    let caller = flows.caller();
    let id = start(&caller, "2").await;
    steps.started.seen().await;
    let answer = cancel(&caller, &id).await;
    steps.stopped.seen().await;
    assert_eq!(answer["status"], "cancelled");
    flows.states.until_status(&id, "blocked").await;
}

fn waiting() -> (ActingAgent, Flows) {
    let agent = agent(Act::Wait(vec![]));
    let own = agent.clone();
    (agent, Flows::new(move || model_flow(&own)))
}

#[tokio::test]
async fn test_real_sdk_raw_agent_cancel_closes_request_owned_client_in_trusted_context() {
    let (agent, flows) = waiting();
    let caller = flows.caller();
    let known = FlowCaller(
        caller
            .0
            .with_header("x-agent-foundry-call-id", "original-call"),
    );
    let id = start(&known, "wait").await;
    agent.until_open(1).await;
    let other = FlowCaller(
        caller
            .0
            .with_header("x-agent-foundry-call-id", "cancel-call"),
    );
    let answer = cancel(&other, &id).await;
    agent.until_open(0).await;
    assert_eq!(answer["status"], "cancelled");
    assert_eq!(answer["output"], json!([]));
    let values = agent.requests().remove(0).values;
    let context = values.get::<RequestContext>().unwrap();
    assert_eq!(context.call_id.as_ref().unwrap().as_str(), "original-call");
    flows.states.until_status(&id, "blocked").await;
}

#[tokio::test]
async fn test_real_sdk_foreground_disconnect_closes_native_raw_agent_and_blocks_resume() {
    let (agent, flows) = waiting();
    let caller = flows.caller();
    let body = FlowCaller::body("wait", json!({"stream": true}));
    let mut reader = Reader::new(caller.0.open(&body).await);
    let created = reader.until("response.created").await;
    let id = created["response"]["id"].as_str().unwrap().to_owned();
    agent.until_open(1).await;
    drop(reader);
    agent.until_open(0).await;
    flows.states.until_status(&id, "blocked").await;
    let more = json!({"previous_response_id": id});
    let next = caller.send("again", more).await;
    assert_eq!(next.answer()["status"], "failed");
    assert_eq!(agent.requests().len(), 1);
}
