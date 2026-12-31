//! What a caller can do with the entity of an agent, and what its state looks like between two programs.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Clock;
use agent_framework_core::types::ErrorKind;
use agent_framework_durable::{
    Backend, DurableAgent, DurableClient, DurableRunRequest, DurableWorkflow, MemoryHub, Tasks,
    TurnListener, Worker,
};
use agent_framework_testkit::{FakeClient, ManualClock, in_time, say};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::bench::{Bench, single, sink};
use crate::host::{Host, chat};
use crate::registered::{configure, configure_with, runs, workflow};
use crate::service::saved_session;

fn time(clock: &ManualClock) -> DateTime<Utc> {
    clock.wall().into()
}

/// A host with the finished turns "short" and "long". The time of "short" is over.
async fn finished(client: &FakeClient) -> (Host, ManualClock) {
    let clock = ManualClock::new();
    let agent = |seconds: u64| {
        let window = Duration::from_secs(seconds);
        let agent = chat(client).with_clock(Arc::new(clock.clone()));
        agent.with_delivery_window(window)
    };
    let mut host = Host::new(agent(60));
    host.say("one", "short").await;
    host.agent = agent(86_400);
    host.say("two", "long").await;
    clock.advance(Duration::from_secs(61));
    (host, clock)
}

fn receipt(host: &Host, turn: &str) -> Value {
    host.raw()["data"]["completionReceipts"][turn].clone()
}

#[tokio::test]
async fn test_registered_entity_rejects_implementation_operations_without_writes() {
    let client = FakeClient::new([say("one")]);
    let mut host = Host::new(chat(&client));
    host.say("hello", "turn").await;
    let before = host.saved.clone();
    for operation in [
        "set_state",
        "_set_state_dict",
        "get_state",
        "persist_state",
        "signal_entity",
        "schedule_new_orchestration",
        "__init__",
        "",
    ] {
        let error = host.call(operation, Some(json!({}))).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{operation}");
        assert!(error.message().contains("is not supported"), "{error}");
        assert_eq!((host.saved.clone(), host.writes), (before.clone(), 1));
    }
}

#[tokio::test]
async fn test_registered_entity_rejects_removed_run_agent_alias() {
    let client = FakeClient::new([say("one")]);
    let mut host = Host::new(chat(&client));
    let request = json!({"message": "ignored", "correlationId": "removed"});
    let error = host.call("run_agent", Some(request)).await.unwrap_err();
    assert!(error.message().contains("'run_agent'"), "{error}");
    assert_eq!((host.writes, client.calls()), (0, 0));
}

#[tokio::test]
async fn test_registered_entity_maintenance_results_and_delete_contract() {
    let client = FakeClient::new(["one", "two"].map(say));
    let (mut host, _clock) = finished(&client).await;
    let expire = "expire_responses";
    assert_eq!(host.call(expire, None).await.unwrap(), Some(json!(1)));
    assert_eq!(host.call(expire, None).await.unwrap(), Some(json!(0)));
    let before = host.raw();
    assert_eq!(host.talk().len(), 4);
    assert_eq!(receipt(&host, "short")["resultState"], "unavailable");
    assert_eq!(host.call("reset", None).await.unwrap(), None);
    let after = host.raw();
    assert_eq!(after["data"]["conversationHistory"], json!([]));
    assert_eq!(after["data"].get("session"), None);
    for name in ["terminalResults", "completionReceipts"] {
        assert_eq!(after["data"][name], before["data"][name]);
    }
    assert_eq!(host.call("delete", None).await.unwrap(), None);
    assert_eq!(host.saved, None);
}

#[tokio::test]
async fn test_sdk_state_cold_reload_preserves_session_continuity_and_canonical_history() {
    let client = FakeClient::new(["one", "two"].map(say));
    let mut host = Host::of(chat(&client), "thread");
    host.say("hello", "c1").await;
    host.agent = chat(&client);
    assert_eq!(host.say("again", "c2").await.text(), "two");
    assert_eq!(client.requests()[1].messages.visible().count(), 3);
    let raw = host.raw();
    let entries = raw["data"]["conversationHistory"].as_array().unwrap();
    let turns: Vec<_> = entries
        .iter()
        .map(|entry| &entry["correlationId"])
        .collect();
    assert_eq!(turns, ["c1", "c1", "c2", "c2"]);
    assert_eq!(saved_session(&host)["session_id"], "@dafx-review@thread");
}

#[tokio::test]
async fn test_sdk_state_duplicate_completion_is_suppressed_without_live_map_mutation() {
    let mut state = crate::state::finished("succeeded", false, false);
    state["data"]["conversationHistory"] = json!([]);
    let client = FakeClient::new([say("must not run")]);
    let mut host = Host::new(chat(&client)).with_state(&state);
    let answer = host.say("ignored", "c").await;
    assert_eq!(answer.text(), "canonical result");
    assert_eq!((host.raw(), host.writes, client.calls()), (state, 0, 0));
}

#[tokio::test]
async fn test_sdk_state_expiry_maintenance_and_reset_preserve_immutable_completion_receipts() {
    let client = FakeClient::new(["one", "two"].map(say));
    let (mut host, _clock) = finished(&client).await;
    host.call("expire_responses", None).await.unwrap();
    for _ in 0..2 {
        assert_eq!(host.raw()["data"]["terminalResults"].get("short"), None);
        let receipt = receipt(&host, "short");
        assert_eq!(receipt["outcome"], "succeeded");
        assert_eq!(receipt["resultState"], "unavailable");
        host.reset().await;
        assert_eq!(host.raw()["data"]["conversationHistory"], json!([]));
    }
}

#[tokio::test]
async fn test_worker_add_agent_registers_real_factory_and_binds_sdk_context() {
    let clock = ManualClock::new();
    let model = FakeClient::new([say("one")]);
    let agent = chat(&model)
        .with_clock(Arc::new(clock.clone()))
        .with_delivery_window(Duration::from_secs(91));
    let mut tasks = Tasks::new();
    agent.register(&mut tasks).unwrap();
    let hub = MemoryHub::with_clock(Arc::new(clock.clone()));
    let _worker = Worker::default()
        .start_in_memory(&hub, Arc::new(tasks))
        .unwrap();
    let agent = DurableClient::new(hub.clone()).agent("review").unwrap();
    let request = DurableRunRequest::new("hello", "turn").unwrap();
    let run = agent.start(&request, None).await.unwrap();
    assert_eq!(in_time(run.answer()).await.response.text(), "one");
    let entity = run.address().entity().unwrap();
    let state = hub.entity(&entity).await.unwrap().unwrap();
    let state: Value = serde_json::from_str(&state).unwrap();
    assert_eq!(state["data"]["session"]["session_id"], entity.to_string());
    let end = &state["data"]["completionReceipts"]["turn"]["resultExpiresAt"];
    let end: DateTime<Utc> = end.as_str().unwrap().parse().unwrap();
    assert_eq!((end - time(&clock)).num_seconds(), 91);
}

#[test]
fn test_worker_delivery_window_configuration_matrix() {
    let model = FakeClient::new([say("one")]);
    for (window, is_valid) in [
        (Duration::ZERO, false),
        (Duration::from_millis(999), false),
        (Duration::from_secs(12), true),
    ] {
        let agent = chat(&model).with_delivery_window(window);
        let result = agent.register(&mut Tasks::new());
        assert_eq!(result.is_ok(), is_valid, "{window:?}");
        if let Err(error) = result {
            assert!(error.message().contains("positive integer"), "{error}");
        }
    }
}

/// The events of a run in its status, when a host shows them and when it does not.
async fn shown(workflow: DurableWorkflow) -> Value {
    let mut tasks = Tasks::new();
    workflow.register(&mut tasks).unwrap();
    let mut bench = Bench::of(tasks);
    let turn = bench.run("shown", "root", json!("go")).await;
    assert_eq!(turn.texts(), ["go"]);
    turn.status
}

fn shown_workflow() -> DurableWorkflow {
    DurableWorkflow::new(|| Ok(single("shown", &sink("node")))).unwrap()
}

#[tokio::test]
async fn test_workflow_context_keeps_event_streaming_enabled_by_default() {
    let status = shown(shown_workflow()).await;
    let events = status["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["event"]["type"] == "output")
    );
}

#[tokio::test]
async fn test_workflow_context_can_select_host_event_streaming() {
    let status = shown(shown_workflow().without_events()).await;
    assert_eq!(status["state"], "completed");
    assert_eq!(status.get("events"), None);
}

#[test]
fn test_worker_rejects_case_insensitive_workflow_name_collision_before_partial_registration() {
    let mut tasks = Tasks::new();
    configure(&mut tasks, &workflow("Orders", "assistant")).unwrap();
    let before = tasks.names();
    configure(&mut tasks, &workflow("orders", "assistant-2")).unwrap_err();
    assert_eq!(tasks.names(), before);
    assert_eq!(runs(&tasks), ["dafx-Orders"]);
}

struct Listener;

impl TurnListener for Listener {}

#[test]
fn test_worker_rejects_shared_workflow_callback_mismatch_before_partial_registration() {
    let mut tasks = Tasks::new();
    let workflow = workflow("shared", "assistant");
    let listeners = [Arc::new(Listener), Arc::new(Listener)];
    let with = |number: usize| {
        let listener: Arc<dyn TurnListener> = Arc::<Listener>::clone(&listeners[number]);
        move |agent: DurableAgent| agent.with_listener(Arc::clone(&listener))
    };
    configure_with(&mut tasks, &workflow, with(0)).unwrap();
    let before = tasks.names();
    let error = configure_with(&mut tasks, &workflow, with(1)).unwrap_err();
    assert!(error.contains("other settings"), "{error}");
    configure_with(&mut tasks, &workflow, with(0)).unwrap();
    assert_eq!(tasks.names(), before);
}

#[test]
fn test_worker_rejects_shared_workflow_delivery_window_mismatch_before_partial_registration() {
    let mut tasks = Tasks::new();
    let workflow = workflow("shared", "assistant");
    let with = |seconds: u64| {
        move |agent: DurableAgent| agent.with_delivery_window(Duration::from_secs(seconds))
    };
    configure_with(&mut tasks, &workflow, with(30)).unwrap();
    let before = tasks.names();
    let error = configure_with(&mut tasks, &workflow, with(31)).unwrap_err();
    assert!(error.contains("other settings"), "{error}");
    assert_eq!(tasks.names(), before);
}
