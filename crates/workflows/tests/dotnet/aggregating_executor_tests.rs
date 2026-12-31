//! .NET: `AggregatingExecutorTests.cs`.

use std::sync::{Arc, Mutex};

use agent_framework_workflows::{Executor, Workflow, WorkflowBuilder};

use super::helpers::{done, show, storage};

/// A workflow that shows each new value.
fn shown(aggregate: &Executor) -> Workflow {
    let build = WorkflowBuilder::new(aggregate).edge(aggregate, show("show"));
    build.build().unwrap()
}

/// The values after each of these messages. Nothing is an empty text.
async fn values(workflow: &Workflow, messages: &[&str]) -> Vec<String> {
    let mut values = Vec::new();
    for message in messages {
        let result = done(workflow.run((*message).to_owned())).await;
        values.push(result.outputs::<String>().concat());
    }
    values
}

fn joined(id: &str) -> Workflow {
    let join = |all: Option<String>, one: String| {
        Some(all.map_or_else(|| one.clone(), |all| format!("{all}+{one}")))
    };
    shown(&Executor::aggregate(id, join).unwrap())
}

#[tokio::test]
async fn aggregating_executor_handle_async_aggregates_incrementally_async() {
    let values = values(&joined("sum"), &["a", "b", "c"]).await;
    assert_eq!(values, ["a", "a+b", "a+b+c"]);
}

#[tokio::test]
async fn aggregating_executor_handle_async_first_call_receives_null_aggregate_async() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let received = Arc::clone(&seen);
    let join = move |all: Option<String>, one: String| {
        received.lock().unwrap().push(all);
        Some(one)
    };
    let executor = Executor::aggregate("first-call", join).unwrap();
    values(&shown(&executor), &["hello"]).await;
    assert_eq!(*seen.lock().unwrap(), [None]);
}

#[tokio::test]
async fn aggregating_executor_handle_async_aggregator_returning_null_clears_state_async() {
    let join =
        |all: Option<String>, one: String| (one != "clear").then(|| all.unwrap_or_default() + &one);
    let executor = Executor::aggregate("nullable", join).unwrap();
    let values = values(&shown(&executor), &["a", "clear", "b"]).await;
    assert_eq!(values, ["a", "", "b"]);
}

#[tokio::test]
async fn aggregating_executor_handle_async_persists_state_between_calls_async() {
    let ticks = ["tick"; 5];
    let workflow = joined("counter");
    let storage = storage();
    let all = values(&workflow, &ticks).await;
    assert_eq!(all.last().unwrap().matches("tick").count(), 5);
    // A checkpoint keeps the value for a new workflow.
    done(
        workflow
            .run("last".to_owned())
            .storage(Arc::clone(&storage)),
    )
    .await;
    let other = joined("counter");
    let id = workflow.last_checkpoint_id().unwrap();
    done(other.resume().checkpoint(id).storage(storage)).await;
    let next = values(&other, &["next"]).await;
    assert_eq!(next, ["tick+tick+tick+tick+tick+last+next"]);
}
