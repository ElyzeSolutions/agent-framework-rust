//! A workflow that writes a user interface.

use crate::support::workflow::{alone, go, starts};
use crate::support::*;
use agent_framework_ag_ui::AgUiWorkflow;

/// The run of a workflow with one executor that says one thing.
async fn play_one(id: &str, words: &'static str) -> Value {
    let executor = starts(id, move |ctx| async move {
        ctx.output(words.to_owned());
        Ok(())
    });
    go(&AgUiWorkflow::new(alone(executor))).await
}

#[tokio::test]
async fn test_workflow_agent_golden_sequence() {
    let events = play_one("generator", "Here is your generated UI content!").await;
    sound(&events);
    has_type(&events, "STEP_STARTED");
    has_type(&events, "STEP_FINISHED");
    has_type(&events, "TEXT_MESSAGE_CONTENT");
}

#[tokio::test]
async fn test_workflow_agent_step_names_match() {
    let events = play_one("my_executor", "Done!").await;
    for kind in ["STEP_STARTED", "STEP_FINISHED"] {
        let names = each(&of_type(&events, kind), "stepName");
        assert!(has(names, "my_executor"), "{kind}");
    }
}

#[tokio::test]
async fn test_workflow_agent_ordered_events() {
    let events = play_one("my_step", "Generated content").await;
    in_order(
        &events,
        &[
            "RUN_STARTED",
            "STEP_STARTED",
            "TEXT_MESSAGE_START",
            "TEXT_MESSAGE_CONTENT",
            "STEP_FINISHED",
            "TEXT_MESSAGE_END",
            "RUN_FINISHED",
        ],
    );
}
