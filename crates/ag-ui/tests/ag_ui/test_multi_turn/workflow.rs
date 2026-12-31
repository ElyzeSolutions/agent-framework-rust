//! A workflow that asks two times.

use crate::support::travel::{planner, united};
use crate::support::workflow::{answers, run};
use crate::support::*;

fn asker(events: &Value) -> Value {
    interrupts_in(events)[0]["metadata"]["agent_framework"]["value"]["agent"].clone()
}

#[tokio::test]
async fn test_workflow_interrupt_resume_round_trip() {
    let planner = planner();
    let first = in_run(
        "thread-wf-multi",
        "run-1",
        &user("Plan a trip to SF")["messages"],
    );
    let first = run(&planner, &first).await;
    bookends(&first);
    no_error(&first);
    assert_eq!(asker(&first), "flights");

    let choice = answers(&interrupts_in(&first)[0]["id"], &json!(dumps(&united())));
    let second = in_run("thread-wf-multi", "run-2", &json!([]));
    let second = run(&planner, &joined(&[second, choice])).await;
    bookends(&second);
    no_error(&second);
    assert_eq!(asker(&second), "hotels");
}
