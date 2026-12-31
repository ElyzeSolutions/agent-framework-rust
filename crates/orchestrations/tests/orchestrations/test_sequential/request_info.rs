//! `test_sequential.py`: a person approves the answers.

use agent_framework_core::types::{AgentResponse, Role};
use agent_framework_orchestrations::{AgentRequestInfoResponse, SequentialBuilder};
use agent_framework_workflows::{Workflow, WorkflowEvent};

use crate::common::{echo, outputs, pairs, streamed};
use crate::helpers::questions;

/// Approves all questions of the last run.
async fn approve(workflow: &Workflow, events: &[WorkflowEvent]) -> Vec<WorkflowEvent> {
    let mut run = workflow.resume();
    for question in questions(events) {
        let answer = AgentRequestInfoResponse::approve();
        run = run.answer(question.request_id.as_str(), answer);
    }
    streamed(run).await
}

#[tokio::test]
async fn test_sequential_ensure_trailing_user_turn_with_request_info_wrapped_agent() {
    let (one, two) = (echo("A1"), echo("A2"));
    let builder = SequentialBuilder::new([&one, &two]).user_turn_last();
    let workflow = builder.with_request_info_for([&one]).build().unwrap();
    let events = streamed(workflow.run("hello".to_owned())).await;
    assert_eq!(questions(&events).len(), 1);
    approve(&workflow, &events).await;
    let seen = two.last_input();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[2].role, Role::USER);
}

/// An answer that waits for its approval is no output.
#[tokio::test]
async fn test_sequential_request_info_last_participant_emits_output() {
    let builder = SequentialBuilder::new([echo("A1"), echo("A2")]);
    let workflow = builder.with_request_info().build().unwrap();
    let mut events = streamed(workflow.run("hello with approval".to_owned())).await;
    let mut rounds = 0;
    while !questions(&events).is_empty() {
        assert_eq!(outputs(&events), pairs(&[]));
        events = approve(&workflow, &events).await;
        rounds += 1;
    }
    assert_eq!(rounds, 2);
    assert_eq!(outputs(&events), pairs(&[("A2", "A2 reply")]));
    let last = events
        .iter()
        .find_map(WorkflowEvent::output::<AgentResponse>);
    assert!(last.is_some());
}
