//! Values for the agents of one workflow.

use agent_framework_testkit::tool;
use agent_framework_workflows::{Context, Executor, RunValues, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use super::{capturing, chain, given, go, shared, yielded};
use crate::helpers::{done, streamed};

/// Runs two agents with these values, and gives what each one got.
async fn two(first: &str, second: &str, values: RunValues, is_live: bool) -> [Value; 2] {
    let (first, second) = (capturing(first), capturing(second));
    let run = go(&chain(&[&first, &second])).values(values);
    if is_live {
        streamed(run).await;
    } else {
        done(run).await;
    }
    [given(&first), given(&second)]
}

#[tokio::test]
async fn test_sequential_kwargs_flow_to_agent() {
    let agent = capturing("seq_agent");
    let values = json!({"endpoint": "https://api.example.com", "version": "v1"});
    streamed(go(&chain(&[&agent])).values(shared(values.clone()))).await;
    assert_eq!(given(&agent), values);
}

#[tokio::test]
async fn test_sequential_kwargs_flow_to_multiple_agents() {
    let values = json!({"key": "value"});
    let found = two("agent1", "agent2", shared(values.clone()), true).await;
    assert_eq!(found, [values.clone(), values]);
}

#[tokio::test]
async fn test_sequential_run_kwargs_flow() {
    let agent = capturing("run_agent");
    let run = go(&chain(&[&agent])).values(RunValues::new().with("test", true));
    done(run).await;
    assert_eq!(given(&agent), json!({"test": true}));
}

#[tokio::test]
async fn test_sequential_run_non_streaming_kwargs_flow() {
    let values = json!({"session_id": "abc123"});
    let found = two("agent1", "agent2", shared(values.clone()), false).await;
    assert_eq!(found, [values.clone(), values]);
}

#[tokio::test]
async fn test_concurrent_kwargs_flow_to_agents() {
    let (one, two) = (capturing("concurrent1"), capturing("concurrent2"));
    let executors = [super::executor(&one, "one"), super::executor(&two, "two")];
    let workflow = super::fan_out(&[&executors[0], &executors[1]]);
    let values = json!({"batch_id": "123"});
    streamed(go(&workflow).values(shared(values.clone()))).await;
    assert_eq!([given(&one), given(&two)], [values.clone(), values]);
}

/// Yields the values of the run.
fn inspector() -> Workflow {
    let handler = |_: String, ctx: Context<(), Value>| async move {
        ctx.output(json!(ctx.values()?.all_json()));
        Ok(())
    };
    let inspector = Executor::function("inspector", handler).unwrap();
    WorkflowBuilder::new(&inspector).build().unwrap()
}

#[tokio::test]
async fn test_kwargs_stored_in_state() {
    let run = go(&inspector()).values(RunValues::new().with("my_kwarg", "my_value"));
    assert_eq!(yielded(run).await, [json!({"my_kwarg": "my_value"})]);
}

#[tokio::test]
async fn test_empty_kwargs_stored_as_empty_dict() {
    assert_eq!(yielded(go(&inspector())).await, [json!({})]);
}

#[tokio::test]
async fn test_kwargs_with_complex_nested_data() {
    let agent = capturing("nested_test");
    let values = json!({
        "level1": {
            "level2": {"level3": ["a", "b", "c"], "number": 42},
            "list": [1, 2, {"nested": true}],
        },
        "tuple_like": [1, 2, 3],
    });
    streamed(go(&chain(&[&agent])).values(shared(values.clone()))).await;
    assert_eq!(given(&agent), values);
}

#[tokio::test]
async fn test_kwargs_reset_context_stores_empty_dict() {
    let agent = capturing("reset_ctx_test");
    streamed(go(&chain(&[&agent]))).await;
    assert_eq!(given(&agent), json!({}));
}

#[tokio::test]
async fn test_global_function_invocation_kwargs_flow_to_all_agents() {
    let values = json!({"tool_param": "shared_value"});
    let found = two("agent1", "agent2", shared(values.clone()), true).await;
    assert_eq!(found, [values.clone(), values]);
}

#[tokio::test]
async fn test_per_executor_function_invocation_kwargs_routes_to_correct_agent() {
    let values = RunValues::new()
        .with_for("agent1", "tool_param", "value_for_agent1")
        .with_for("agent2", "tool_param", "value_for_agent2");
    let expected = [
        json!({"tool_param": "value_for_agent1"}),
        json!({"tool_param": "value_for_agent2"}),
    ];
    assert_eq!(two("agent1", "agent2", values, true).await, expected);
}

#[tokio::test]
async fn test_global_and_per_executor_function_invocation_kwargs_are_merged() {
    let values = shared(json!({"shared": "value", "overridden": "global"}))
        .with_for("agent1", "overridden", "agent1")
        .with_for("agent2", "agent_only", true);
    let expected = [
        json!({"shared": "value", "overridden": "agent1"}),
        json!({"shared": "value", "overridden": "global", "agent_only": true}),
    ];
    assert_eq!(two("agent1", "agent2", values, true).await, expected);
}

#[tokio::test]
async fn test_per_executor_kwargs_unmatched_agent_gets_none() {
    let values = RunValues::new().with_for("agent1", "tool_param", "only_for_agent1");
    let expected = [json!({"tool_param": "only_for_agent1"}), json!({})];
    assert_eq!(two("agent1", "agent2", values, true).await, expected);
}

#[tokio::test]
async fn test_runtime_tools_are_not_written_to_checkpoints() {
    use agent_framework_workflows::CheckpointStorage as _;

    let folder = crate::helpers::TempFolder::new();
    let storage = folder.storage();
    let workflow = chain(&[&capturing("checkpoint_agent")]);
    let run = go(&workflow).tools([tool("runtime_tool", &[], |_| String::new())]);
    done(run.storage(crate::helpers::shared(&storage))).await;
    let saved = storage.list(workflow.name()).await.unwrap();
    assert!(!saved.is_empty());
    for checkpoint in saved {
        let json = serde_json::to_string(&checkpoint).unwrap();
        assert!(!json.contains("runtime_tool"), "{json}");
    }
}
