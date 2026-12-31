//! The ids of the run and the thread that come from the model service.

use std::time::Duration;

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, PredictState, RequestFacts};
use futures_util::StreamExt as _;
use tokio::time::timeout;

use crate::support::*;

fn from_service() -> Value {
    json!([{
        "contents": [{"type": "text", "text": "Hello, user!"}],
        "response_id": "resp_67890",
        "conversation_id": "conv_12345",
    }])
}

#[tokio::test]
async fn test_service_thread_id_when_there_are_updates() {
    let events = play(&AgUiAgent::new(Stub::new(&from_service())), &user("Hi")).await;

    assert_eq!(events[0]["type"], "RUN_STARTED");
    assert_eq!(events[0]["runId"], "resp_67890");
    assert_eq!(events[0]["threadId"], "conv_12345");
    assert_eq!(last(&events)["type"], "RUN_FINISHED");
}

#[tokio::test]
async fn test_service_thread_id_when_no_user_message() {
    let agent = AgUiAgent::new(Stub::new(&json!([])));
    let events = play(&agent, &json!({"messages": []})).await;

    assert_eq!(types(&events), ["RUN_STARTED", "RUN_FINISHED"]);
    assert!(is_filled(&events[0]["threadId"]));
}

#[tokio::test]
async fn test_service_thread_id_when_user_supplied_thread_id() {
    let agent = AgUiAgent::new(Stub::new(&json!([])));
    let input = json!({"messages": [{"role": "user", "content": "Hi"}], "threadId": "conv_12345"});
    let events = play(&agent, &input).await;

    assert_eq!(events[0]["type"], "RUN_STARTED");
    assert_eq!(events[0]["threadId"], "conv_12345");
    assert_eq!(last(&events)["type"], "RUN_FINISHED");
}

#[tokio::test]
async fn test_run_started_is_emitted_before_agent_updates_when_ids_are_supplied() {
    let stub = Stub::gated(&json!([]));
    let options = AgUiOptions::new()
        .state_field("document", json!({"type": "string"}))
        .predict(PredictState::new("document", "write_doc", "content"));
    let agent = AgUiAgent::with_options(stub.clone(), options);
    let input = json!({
        "messages": [{"role": "user", "content": "Hi"}],
        "state": {"document": "draft"},
        "threadId": "thread-1",
        "runId": "run-1",
    });

    let mut stream = agent.run(run_input(&input), RequestFacts::new());
    let mut opening = Vec::new();
    for _ in 0..3 {
        let event = timeout(Duration::from_secs(5), stream.next()).await;
        opening.push(as_json(event.expect("in time").unwrap().unwrap()));
    }
    stub.open();
    let rest: Vec<_> = stream.map(|event| as_json(event.unwrap())).collect().await;
    let (opening, rest) = (Value::from(opening), Value::from(rest));

    assert_eq!(types(&opening), ["RUN_STARTED", "CUSTOM", "STATE_SNAPSHOT"]);
    assert_eq!(opening[0]["threadId"], "thread-1");
    assert_eq!(opening[0]["runId"], "run-1");
    assert_eq!(opening[1]["name"], "PredictState");
    assert_eq!(opening[2]["snapshot"], json!({"document": "draft"}));
    assert_eq!(of_type(&rest, "RUN_STARTED"), json!([]));
    assert_ne!(of_type(&rest, "TEXT_MESSAGE_CONTENT"), json!([]));
    let end = last(&rest);
    assert_eq!(end["type"], "RUN_FINISHED");
    assert_eq!(end["threadId"], "thread-1");
    assert_eq!(end["runId"], "run-1");
}

#[tokio::test]
async fn test_run_started_waits_for_service_run_id_when_only_thread_id_is_supplied() {
    let agent = AgUiAgent::new(Stub::new(&from_service()));
    let input = json!({"messages": [{"role": "user", "content": "Hi"}], "threadId": "thread-1"});
    let events = play(&agent, &input).await;

    assert_eq!(len(&of_type(&events, "RUN_STARTED")), 1);
    assert_eq!(events[0]["type"], "RUN_STARTED");
    assert_eq!(events[0]["threadId"], "thread-1");
    assert_eq!(events[0]["runId"], "resp_67890");
    assert_eq!(last(&events)["type"], "RUN_FINISHED");
}
