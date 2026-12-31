//! The state of an agent executor in a checkpoint.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{
    AgentResponse, Content, ErrorKind, FunctionCall, FunctionResult, JsonMap, Message,
};
use agent_framework_workflows::CheckpointStorage as _;
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorRequest, Executor, InMemoryCheckpointStorage, RunnerContext,
    WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::agents::{FakeAgent, lines, said};
use crate::helpers::{done, execute, shared};

fn executor(change: fn(AgentExecutor) -> AgentExecutor) -> Executor {
    let agent = FakeAgent::counting("a", "A");
    change(AgentExecutor::new(agent)).build().unwrap()
}

async fn saved(executor: &Executor) -> JsonMap {
    executor.save_state().await.unwrap().unwrap()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a test writes the JSON in the call"
)]
fn map(value: Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

/// Messages that wait in the executor for the next request.
async fn with_messages(executor: &Executor, messages: Vec<Message>) {
    let request = AgentExecutorRequest::quiet(messages);
    let context = RunnerContext::default();
    execute(executor, request, &context).await.unwrap();
}

#[tokio::test]
async fn test_agent_executor_checkpoint_stores_and_restores_state() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let session = Session::new();
    session.set("history", json!({"messages": ["Initial message 1"]}));
    let build = |session: &Session| {
        let agents = [FakeAgent::counting("a", "A"), FakeAgent::counting("b", "B")];
        let [a, b] = agents.clone();
        let a = AgentExecutor::new(a).id("exec_a").session(session);
        let a = a.build().unwrap();
        let b = AgentExecutor::new(b).id("exec_b").build().unwrap();
        let workflow = WorkflowBuilder::new(&a).edge(&a, &b).name("saved");
        let workflow = workflow.checkpoints(shared(&storage)).build().unwrap();
        (agents, a, workflow)
    };
    let (agents, _, workflow) = build(&session);
    let run = workflow.run("First workflow run".to_owned());
    let first = done(run).await;
    assert_eq!(first.outputs::<AgentResponse>().len(), 2);
    assert_eq!(agents[0].runs(), 1);

    let checkpoints = storage.list("saved").await.unwrap();
    // After the first round: the first agent ran, and its answer waits for the second one.
    let checkpoint = checkpoints.iter().find(|one| one.iteration_count == 1);
    let checkpoint = checkpoint.unwrap();
    let state = &checkpoint.state["_executor_state"]["exec_a"];
    assert_eq!(state["agent_session"]["session_id"], session.id());
    assert_eq!(
        state["agent_session"]["state"]["history"]["messages"][0],
        "Initial message 1"
    );
    for field in [
        "cache",
        "pending_agent_requests",
        "pending_responses_to_agent",
    ] {
        assert!(state.get(field).is_some(), "{field}");
    }

    let other = Session::new();
    let (agents, restored, workflow) = build(&other);
    let run = workflow.resume().checkpoint(&checkpoint.checkpoint_id);
    let result = done(run).await;
    assert_eq!(result.outputs::<AgentResponse>().len(), 1);
    // The first agent ran before the checkpoint. Only the second one runs again.
    assert_eq!((agents[0].runs(), agents[1].runs()), (0, 1));
    assert_eq!(
        saved(&restored).await["agent_session"]["session_id"],
        session.id()
    );
}

#[tokio::test]
async fn test_agent_executor_save_and_restore_state_directly() {
    let session = Session::new();
    session.set("history", json!({"messages": ["Message in session 1"]}));
    let agent = FakeAgent::counting("direct_test_agent", "DirectTestAgent");
    let first = AgentExecutor::new(agent).session(&session).build().unwrap();
    let messages = vec![
        Message::user("Cached user message"),
        Message::assistant("Cached assistant response"),
    ];
    with_messages(&first, messages.clone()).await;
    let state = saved(&first).await;
    assert_eq!(state["agent_session"]["session_id"], session.id());

    let second = executor(|agent| agent);
    assert_eq!(saved(&second).await["cache"], json!([]));
    second.restore_state(state).await.unwrap();
    let restored = saved(&second).await;
    let cache: Vec<Message> = serde_json::from_value(restored["cache"].clone()).unwrap();
    assert_eq!(cache, messages);
    assert_eq!(restored["agent_session"]["session_id"], session.id());
}

#[tokio::test]
async fn test_checkpoint_save_does_not_include_context_mode() {
    let state = saved(&executor(AgentExecutor::last_answer_only)).await;
    assert_eq!(state.get("context_mode"), None);
    assert!(state.contains_key("cache") && state.contains_key("agent_session"));
}

#[tokio::test]
async fn test_checkpoint_restore_works_without_context_mode_in_state() {
    let agent = FakeAgent::counting("a", "A");
    let shared: Arc<FakeAgent> = Arc::clone(&agent);
    let executor = AgentExecutor::new(shared)
        .last_answer_only()
        .build()
        .unwrap();
    let state = map(json!({
        "cache": [Message::user("cached msg")],
        "full_conversation": [],
        "agent_session": Session::new(),
        "pending_agent_requests": {},
        "pending_responses_to_agent": [],
    }));
    executor.restore_state(state).await.unwrap();
    // The restored message is there, and the setting of the author still counts.
    let first = AgentExecutor::new(FakeAgent::saying("b", "B", "from B"));
    let first = first.build().unwrap();
    let workflow = WorkflowBuilder::new(&first).edge(&first, &executor).build();
    let run = workflow.unwrap().run("start".to_owned());
    done(run).await;
    let expected = said(&[("user", "cached msg"), ("assistant", "from B")]);
    assert_eq!(lines(&agent.last_input()), expected);
}

#[tokio::test]
async fn test_agent_executor_checkpoint_state_public_schema_keys() {
    let executor = executor(|agent| agent);
    with_messages(&executor, vec![Message::user("hello")]).await;
    let state = saved(&executor).await;
    let keys: BTreeSet<&str> = state.keys().map(String::as_str).collect();
    let expected = [
        "agent_session",
        "cache",
        "full_conversation",
        "pending_agent_requests",
        "pending_request_order",
        "pending_responses_to_agent",
    ];
    assert_eq!(keys, expected.into());
    assert_eq!(state["cache"].as_array().unwrap().len(), 1);
    assert!(state["agent_session"]["session_id"].is_string());
}

#[tokio::test]
async fn test_agent_executor_checkpoint_restore_missing_optional_fields() {
    let executor = executor(|agent| agent);
    with_messages(&executor, vec![Message::user("stale")]).await;
    executor.restore_state(JsonMap::new()).await.unwrap();
    let state = saved(&executor).await;
    for field in ["cache", "full_conversation", "pending_responses_to_agent"] {
        assert_eq!(state[field], json!([]), "{field}");
    }
    assert_eq!(state["pending_agent_requests"], json!({}));
    assert_eq!(state["pending_request_order"], json!([]));
}

/// A question of an agent to the host.
fn call() -> Content {
    let mut call = FunctionCall::new("call-1", "tool", "{}");
    call.id = Some("request-1".to_owned());
    call.into()
}

#[tokio::test]
async fn test_agent_executor_restores_legacy_pending_request_order() {
    let executor = executor(|agent| agent);
    let state = map(json!({"pending_agent_requests": {"request-1": call()}}));
    executor.restore_state(state).await.unwrap();
    assert_eq!(
        saved(&executor).await["pending_request_order"],
        json!(["request-1"])
    );
}

/// The error text of a state that cannot be restored.
async fn refused(state: Value) -> String {
    let error = executor(|agent| agent).restore_state(map(state)).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    error.message().to_owned()
}

#[tokio::test]
async fn test_agent_executor_rejects_ambiguous_legacy_partial_checkpoint() {
    let result = Content::from(FunctionResult::new("call-2", vec!["done".into()]));
    let one = json!({"pending_agent_requests": {"request-1": call()}, "pending_responses_to_agent": [result]});
    let two = json!({"pending_agent_requests": {}, "pending_responses_to_agent": [result, result]});
    for state in [one, two] {
        assert!(refused(state).await.contains("pending_request_order"));
    }
}

#[tokio::test]
async fn test_agent_executor_checkpoint_restore_rejects_malformed_fields() {
    let cases = [
        (json!({"cache": "not-a-list"}), "'cache'"),
        (json!({"cache": ["not-a-message"]}), "'cache'[0]"),
        (
            json!({"pending_responses_to_agent": ["bad"]}),
            "'pending_responses_to_agent'[0]",
        ),
        (
            json!({"pending_request_order": "not-a-list"}),
            "'pending_request_order'",
        ),
        (
            json!({"pending_request_order": [1]}),
            "'pending_request_order'[0]",
        ),
        (
            json!({"pending_request_order": ["req", "req"]}),
            "duplicate IDs",
        ),
        (
            json!({"pending_agent_requests": {"request-1": call()}, "pending_request_order": []}),
            "must include every pending request ID",
        ),
        (json!({"agent_session": "not-a-dict"}), "'agent_session'"),
        (json!({"agent_session": {}}), "'agent_session.session_id'"),
        (
            json!({"agent_session": {"session_id": 1}}),
            "'agent_session.session_id'",
        ),
        (
            json!({"agent_session": {"session_id": "s", "state": []}}),
            "'agent_session.state'",
        ),
        (
            json!({"pending_agent_requests": []}),
            "'pending_agent_requests'",
        ),
        (
            json!({"pending_agent_requests": {"req": "not-content"}}),
            "pending_agent_requests['req']",
        ),
    ];
    for (state, part) in cases {
        let text = refused(state).await;
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[tokio::test]
async fn test_agent_executor_checkpoint_restore_ignores_unknown_keys() {
    let executor = executor(|agent| agent);
    let state = json!({"cache": [Message::user("ok")], "future_field": {"ignored": true}});
    executor.restore_state(map(state)).await.unwrap();
    let state = saved(&executor).await;
    assert_eq!(state["cache"].as_array().unwrap().len(), 1);
    assert_eq!(state.get("future_field"), None);
}
