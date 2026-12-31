//! Workflows with names of the first and of the second generation.

use agent_framework_durable::names::{AddressVersion, child_instance_id};
use agent_framework_durable::{DurableWorkflow, Tasks, WorkflowClient};
use agent_framework_workflows::Workflow;
use serde_json::json;

use crate::bench::{Bench, Board, Todo, node, pass, single};
use crate::registered::{outer, runs, steps};
use agent_framework_testkit::{FakeClient, say};

/// A worker that goes on with the old runs, and gives new runs a name of the second generation.
fn both(make: impl Fn() -> Workflow + Clone + Send + Sync + 'static) -> Tasks {
    let mut tasks = Tasks::new();
    for address in [AddressVersion::V1, AddressVersion::V2] {
        let make = make.clone();
        let workflow = DurableWorkflow::new(move || Ok(make())).unwrap();
        workflow.with_address(address).register(&mut tasks).unwrap();
    }
    tasks
}

/// `dafx-v2-orders` is the name of `orders` in the second generation, so there `v2-orders` is no name.
#[test]
fn test_workflow_registration_separates_historical_formatting_and_two_phase_eligibility() {
    let workflow = || {
        let client = FakeClient::new([say("x")]);
        DurableWorkflow::new(move || Ok(single("v2-orders", &node("chat", &client)))).unwrap()
    };
    let mut tasks = Tasks::new();
    let second = workflow().with_address(AddressVersion::V2);
    second.register(&mut tasks).unwrap_err();
    assert_eq!(tasks.names(), Tasks::new().names());
    let first = workflow().with_address(AddressVersion::V1);
    first.register(&mut tasks).unwrap();
    assert_eq!(runs(&tasks), ["dafx-v2-orders"]);
}

#[tokio::test]
async fn test_nested_workflow_dispatch_and_cold_replay_preserve_recorded_generation() {
    let make = || {
        let inner = single("audit-inner", &pass("b"));
        outer("audit-mixed", &[("sub", inner)])
    };
    for prefix in ["dafx-", "dafx-v2-"] {
        let tasks = both(make);
        // A step has no generation in its name.
        let known = ["dafx-audit-inner-b", "dafx-audit-mixed-router"];
        assert_eq!(steps(&tasks), known);
        let mut bench = Bench::of(tasks);
        let input = json!({ "_durable_workflow_version": 2, "input": "go" });
        let name = format!("{prefix}audit-mixed");
        let turn = bench.start_as(&name, "original-root", None, &input).await;
        let Todo::Activity { id, name, input } = turn.only().clone() else {
            panic!("a step: {turn:?}");
        };
        let result = bench.activity(&name, input).await.unwrap();
        let done = crate::bench::completed(id, &result);
        let turn = bench.feed("original-root", vec![done]).await;
        bench.same_after_restart("original-root", &turn).await;
        let Todo::Child { name, instance, .. } = turn.only() else {
            panic!("an inner run: {turn:?}");
        };
        assert_eq!(*name, format!("{prefix}audit-inner"));
        let wanted = child_instance_id("original-root", "sub", 0).unwrap();
        assert_eq!(*instance, wanted);
        let input = turn.only().input().clone();
        let start = bench.start_as(name, instance, Some("original-root"), &input);
        let started = start.await;
        assert_eq!(started.only().name(), "dafx-audit-inner-b");
        bench.same_after_restart(instance, &started).await;
    }
}

#[tokio::test]
async fn test_generated_workflow_replays_historical_dispatch_and_versions_only_new_starts() {
    let client = FakeClient::new([say("x")]);
    let model = client.clone();
    let make = move || single("schema-workflow", &node("chat", &model));
    let instance = "original-workflow-id";
    for prefix in ["dafx-", "dafx-v2-"] {
        let mut bench = Bench::of(both(make.clone()));
        let input = json!({ "_durable_workflow_version": 2, "input": "hello" });
        let name = format!("{prefix}schema-workflow");
        let turn = bench.start_as(&name, instance, None, &input).await;
        let entity = format!("@{prefix}schema-workflow-chat@{instance}");
        assert_eq!(turn.only().name(), entity);
        bench.same_after_restart(instance, &turn).await;
    }
    assert_eq!(client.calls(), 0);
    let board = Board::default();
    let new = WorkflowClient::new(board.clone(), "schema-workflow").unwrap();
    let new = new.with_address(AddressVersion::V2);
    new.start_as(instance, "hello").await.unwrap();
    let started = board.started();
    assert_eq!(started[0].name, "dafx-v2-schema-workflow");
    assert_eq!(started[0].id, instance);
}
