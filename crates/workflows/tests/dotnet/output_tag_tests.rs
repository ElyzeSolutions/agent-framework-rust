//! .NET: `OutputTagTests.cs`.

use agent_framework_workflows::{WorkflowBuilder, WorkflowEvent};

use super::helpers::{done, forward, show};

#[tokio::test]
async fn workflow_output_event_extracts_only_assignable_results() {
    let (start, inventory) = (forward("start"), show("inventory"));
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &inventory)
        .intermediate_from([&inventory]);
    let workflow = build.build().unwrap();
    let result = done(workflow.run("inventory total".to_owned())).await;
    let shown = |event: &&WorkflowEvent| event.name() == "intermediate";
    let event = result.events().iter().find(shown).unwrap();
    assert_eq!(event.data().unwrap().get::<i64>(), None);
    assert_eq!(
        event.data().unwrap().get(),
        Some("inventory total".to_owned())
    );
    assert_eq!(event.executor_id(), Some("inventory"));
}
