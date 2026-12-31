//! The values of the program that an agent gets.

use agent_framework_core::types::JsonMap;
use agent_framework_workflows::{AgentExecutor, RunValues, WorkflowBuilder};
use serde_json::{Value, json};

use crate::agents::FakeAgent;
use crate::helpers::done;

/// The values that the agent in the executor `exec_a` gets.
async fn given(values: Option<RunValues>) -> JsonMap {
    let agent = FakeAgent::saying("a", "A", "ok");
    let executor = AgentExecutor::new(std::sync::Arc::<FakeAgent>::clone(&agent));
    let executor = executor.id("exec_a").build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).build().unwrap();
    let mut run = workflow.run("hello".to_owned());
    if let Some(values) = values {
        run = run.values(values);
    }
    done(run).await;
    agent.requests()[0].values.all_json().clone()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a test writes the JSON in the call"
)]
fn map(value: Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

#[tokio::test]
async fn test_prepare_agent_run_args_extracts_invocation_kwargs() {
    let values = RunValues::new().with("key", "val").with("other", 1);
    assert_eq!(
        given(Some(values)).await,
        map(json!({"key": "val", "other": 1}))
    );
}

#[tokio::test]
async fn test_prepare_agent_run_args_returns_none_when_no_kwargs() {
    assert_eq!(given(Some(RunValues::new())).await, JsonMap::new());
}

#[tokio::test]
async fn test_resolve_executor_kwargs_returns_none_for_none_input() {
    assert_eq!(given(None).await, JsonMap::new());
}

#[tokio::test]
async fn test_prepare_executor_run_kwargs_resolves_channels_and_removes_internal_state() {
    let values = RunValues::new().with("shared", "G");
    let values = values.with_for("exec_a", "specific", "A");
    let values = values.with_for("other", "ignored", true);
    let expected = json!({"shared": "G", "specific": "A"});
    assert_eq!(given(Some(values)).await, map(expected));
}

#[tokio::test]
async fn test_resolve_executor_kwargs_returns_global_kwargs() {
    let values = RunValues::new().with("tool_param", "value");
    assert_eq!(
        given(Some(values)).await,
        map(json!({"tool_param": "value"}))
    );
}

/// Values for this agent and for another one.
fn for_two(own: &str) -> RunValues {
    let values = RunValues::new().with_for(own, "my_param", 42);
    values.with_for("exec_b", "other_param", 99)
}

#[tokio::test]
async fn test_resolve_executor_kwargs_returns_per_executor_kwargs() {
    let given = given(Some(for_two("exec_a"))).await;
    assert_eq!(given, map(json!({"my_param": 42})));
}

#[tokio::test]
async fn test_prepare_agent_run_args_per_executor_resolution() {
    // The name of the agent means its executor.
    let given = given(Some(for_two("A"))).await;
    assert_eq!(given, map(json!({"my_param": 42})));
}

#[tokio::test]
async fn test_resolve_executor_kwargs_returns_none_for_unmatched_per_executor() {
    assert_eq!(given(Some(for_two("exec_c"))).await, JsonMap::new());
}

#[tokio::test]
async fn test_resolve_executor_kwargs_merges_executor_id_over_global() {
    let values = RunValues::new()
        .with("global", true)
        .with("specific", false);
    let values = values.with_for("exec_a", "specific", true);
    let expected = json!({"global": true, "specific": true});
    assert_eq!(given(Some(values)).await, map(expected));
}

#[test]
fn test_resolve_executor_kwargs_empty_per_executor_keeps_global_kwargs() {
    let json = json!({"shared": {"global_key": "global_val"}, "executors": {"exec_a": {}}});
    let values: RunValues = serde_json::from_value(json).unwrap();
    assert_eq!(
        values.get_for("exec_a"),
        map(json!({"global_key": "global_val"}))
    );
}

#[tokio::test]
async fn test_prepare_agent_run_args_per_executor_no_match() {
    let values = RunValues::new().with_for("exec_b", "other_tool_key", "other_val");
    assert_eq!(given(Some(values)).await, JsonMap::new());
}
