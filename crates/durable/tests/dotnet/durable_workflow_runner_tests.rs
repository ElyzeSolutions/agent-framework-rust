//! A run has a limit for its rounds.

use agent_framework_workflows::WorkflowBuilder;
use serde_json::json;

use crate::bench::{Bench, pass, sink};

#[tokio::test]
async fn run_workflow_orchestration_async_cyclic_workflow_exceeds_limit_throws_and_does_not_log_completion_async()
 {
    let mut bench = Bench::new(|| {
        let (first, second) = (pass("first"), pass("second"));
        let build = WorkflowBuilder::new(&first)
            .name("rounds")
            .max_iterations(3);
        build
            .edge(&first, &second)
            .edge(&second, &first)
            .build()
            .unwrap()
    });
    let turn = bench.run("rounds", "root", json!("start")).await;
    let text = "Workflow did not converge after 3 iterations.";
    assert!(turn.failure().contains(text), "{}", turn.failure());
    assert_eq!(turn.status["state"], "failed");
    assert_eq!(bench.steps.len(), 3);
}

#[tokio::test]
async fn run_workflow_orchestration_async_workflow_completes_at_limit_returns_result_async() {
    let mut bench = Bench::new(|| {
        let (first, second) = (pass("first"), sink("second"));
        let build = WorkflowBuilder::new(&first)
            .name("rounds")
            .max_iterations(2);
        build.edge(&first, &second).build().unwrap()
    });
    let turn = bench.run("rounds", "root", json!("start")).await;
    assert_eq!(turn.texts(), ["start"]);
    assert_eq!(bench.steps.len(), 2);
}
