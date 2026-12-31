//! A workflow that goes in a circle ends at its limit.

use agent_framework_workflows::WorkflowBuilder;
use serde_json::json;

use crate::bench::{Bench, pass, sink};

#[tokio::test]
async fn run_workflow_orchestration_async_cyclic_workflow_exceeds_limit_throws_and_does_not_log_completion_async()
 {
    let mut bench = Bench::new(|| {
        let (first, second) = (pass("first"), pass("second"));
        let build = WorkflowBuilder::new(&first).name("cycle").max_iterations(3);
        let build = build.edge(&first, &second).edge(&second, &first);
        build.build().unwrap()
    });
    let turn = bench.run("cycle", "root", json!("start")).await;
    assert!(turn.failure().contains("after 3 iterations"), "{turn:?}");
    assert_eq!(turn.status["state"], "failed");
    let steps = ["first", "second", "first"].map(|id| format!("dafx-cycle-{id}"));
    assert_eq!(bench.steps, steps);
    bench.same_after_restart("root", &turn).await;
}

#[tokio::test]
async fn run_workflow_orchestration_async_workflow_completes_at_limit_returns_result_async() {
    let mut bench = Bench::new(|| {
        let (first, second) = (pass("first"), sink("second"));
        let build = WorkflowBuilder::new(&first).name("line").max_iterations(2);
        build.edge(&first, &second).build().unwrap()
    });
    let turn = bench.run("line", "root", json!("start")).await;
    assert_eq!(turn.texts(), ["start"]);
    assert_eq!(bench.steps.len(), 2);
}
