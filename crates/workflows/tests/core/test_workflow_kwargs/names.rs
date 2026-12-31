//! Which executor a value is for.

use agent_framework_workflows::{RunValues, WorkflowBuilder};
use serde_json::json;

use super::{capturing, chain, executor, given, go};
use crate::helpers::{done, streamed};
use crate::logs::logs_during;

#[tokio::test]
async fn test_explicit_agent_name_routes_to_executor_id() {
    let (one, two) = (capturing("agent1"), capturing("agent2"));
    let (first, second) = (executor(&one, "executor1"), executor(&two, "executor2"));
    let build = WorkflowBuilder::new(&first).edge(&first, &second);
    let values = RunValues::new()
        .with_for("agent1", "api_key", "agent1-only")
        .with_for("agent2", "api_key", "agent2-only");
    done(go(&build.build().unwrap()).values(values)).await;
    assert_eq!(given(&one), json!({"api_key": "agent1-only"}));
    assert_eq!(given(&two), json!({"api_key": "agent2-only"}));
}

/// No name is special, also not the one that Python once used for all agents.
#[tokio::test]
async fn test_explicit_global_agent_name_alias_targets_executor() {
    let (one, sibling) = (capturing("__global__"), capturing("sibling"));
    let first = executor(&one, "global_agent");
    let build = WorkflowBuilder::new(&first).edge(&first, &sibling);
    let values = RunValues::new().with_for("__global__", "targeted", true);
    done(go(&build.build().unwrap()).values(values)).await;
    assert_eq!(given(&one), json!({"targeted": true}));
    assert_eq!(given(&sibling), json!({}));
}

async fn logs(values: RunValues) -> Vec<String> {
    let run = go(&chain(&[&capturing("agent1")])).values(values);
    logs_during(streamed(run)).await.1
}

#[tokio::test]
async fn test_resolve_invocation_kwargs_logs_per_executor() {
    let lines = logs(RunValues::new().with_for("agent1", "key", "val")).await;
    let line = lines.iter().find(|line| line.contains("per-executor"));
    assert!(line.is_some_and(|line| line.contains("INFO") && !line.contains("val ")));
}

#[tokio::test]
async fn test_resolve_invocation_kwargs_logs_global() {
    let lines = logs(RunValues::new().with("tool_key", "tool_val")).await;
    assert!(lines.iter().any(|line| line.contains("global kwargs")));
    assert!(!lines.iter().any(|line| line.contains("tool_val")));
}
