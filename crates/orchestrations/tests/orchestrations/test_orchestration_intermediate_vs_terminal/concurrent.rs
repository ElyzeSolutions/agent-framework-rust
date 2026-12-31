//! All at the same time.

use std::sync::Arc;

use agent_framework_orchestrations::{ConcurrentBuilder, ParticipantName};
use agent_framework_testkit::ScriptedAgent;

use super::{as_agent, hello, speakers};
use crate::common::{done, echo, outputs, pairs};

fn two() -> (ConcurrentBuilder, Arc<ScriptedAgent>) {
    let first = echo("A");
    (
        ConcurrentBuilder::new([Arc::clone(&first), echo("B")]),
        first,
    )
}

#[tokio::test]
async fn test_concurrent_default_only_aggregator_is_output() {
    let events = hello(&two().0.build().unwrap()).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_eq!(speakers(&events), (vec!["aggregator".to_owned()], vec![]));
}

#[tokio::test]
async fn test_concurrent_output_from_designates_workflow_output_participants() {
    let (builder, first) = two();
    let chosen = [ParticipantName::from(&first), "B".into()];
    let workflow = builder.output_from(chosen).build().unwrap();
    let result = done(workflow.run("hello".to_owned())).await;
    assert_eq!(result.output_values().len(), 3);
}

#[tokio::test]
async fn test_concurrent_intermediate_output_from_surface_as_intermediate() {
    let (builder, first) = two();
    let chosen = [ParticipantName::from(&first), "B".into()];
    let workflow = builder.intermediate_from(chosen).build().unwrap();
    let events = hello(&workflow).await;
    let (ends, progress) = speakers(&events);
    assert_eq!(ends, ["aggregator"]);
    assert_eq!(progress, ["A", "B"]);
}

#[tokio::test]
async fn test_concurrent_default_as_agent_participants_keep_text_content() {
    let parts = as_agent(&two().0.build().unwrap()).await;
    let expected = [("text", "A reply"), ("text", "B reply")];
    assert_eq!(parts, pairs(&expected));
}
