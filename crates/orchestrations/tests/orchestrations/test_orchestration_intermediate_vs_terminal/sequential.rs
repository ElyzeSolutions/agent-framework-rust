//! One after the other.

use std::sync::Arc;

use agent_framework_orchestrations::{ParticipantName, SequentialBuilder};

use super::{as_agent, hello, speakers};
use crate::common::{done, echo, outputs, pairs};
use crate::helpers::ids;

fn three() -> SequentialBuilder {
    SequentialBuilder::new([echo("A"), echo("B"), echo("C")])
}

#[tokio::test]
async fn test_sequential_default_only_terminator_is_output() {
    let events = hello(&three().build().unwrap()).await;
    assert_eq!(outputs(&events), pairs(&[("C", "C reply")]));
    assert_eq!(speakers(&events).1, [""; 0]);
}

#[tokio::test]
async fn test_sequential_output_from_designates_workflow_output_participants() {
    let workflow = three().output_from(["A", "B", "C"]).build().unwrap();
    let result = done(workflow.run("hello".to_owned())).await;
    assert_eq!(result.output_values().len(), 3);
}

#[tokio::test]
async fn test_sequential_intermediate_output_from_surface_as_intermediate() {
    let first = echo("A");
    let builder = SequentialBuilder::new([Arc::clone(&first), echo("B"), echo("C")]);
    let chosen = [ParticipantName::from(&first), "B".into()];
    let workflow = builder.intermediate_from(chosen).build().unwrap();
    let events = hello(&workflow).await;
    let (ends, progress) = speakers(&events);
    assert_eq!(ends, ["C"]);
    assert_eq!(progress, ["A", "B"]);
}

#[tokio::test]
async fn test_sequential_intermediate_can_demote_default_terminator() {
    let workflow = three().intermediate_from(["C"]).build().unwrap();
    let events = hello(&workflow).await;
    let (ends, progress) = speakers(&events);
    assert_eq!(ends, [""; 0]);
    assert_eq!(progress, ["C"]);
}

#[tokio::test]
async fn test_sequential_get_outputs_returns_terminator_only() {
    let builder = SequentialBuilder::new([echo("A"), echo("B")]);
    let result = done(builder.build().unwrap().run("hi".to_owned())).await;
    assert_eq!(result.output_values().len(), 1);
}

#[tokio::test]
async fn test_sequential_default_as_agent_forwards_original_content_types() {
    let parts = as_agent(&three().build().unwrap()).await;
    assert_eq!(parts, pairs(&[("text", "C reply")]));
}

#[tokio::test]
async fn test_sequential_as_agent_output_from_all_text() {
    let workflow = three().output_from(["A", "B", "C"]).build().unwrap();
    let expected = [
        ("text", "A reply"),
        ("text", "B reply"),
        ("text", "C reply"),
    ];
    assert_eq!(as_agent(&workflow).await, pairs(&expected));
}

#[tokio::test]
async fn test_sequential_as_agent_intermediate_output_from_keeps_text_content() {
    let workflow = three().intermediate_from(["A", "B"]).build().unwrap();
    let expected = [
        ("text", "A reply"),
        ("text", "B reply"),
        ("text", "C reply"),
    ];
    assert_eq!(as_agent(&workflow).await, pairs(&expected));
}

#[test]
fn test_sequential_output_from_all_selects_all_participants() {
    let workflow = three().output_from_all().build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["A", "B", "C"]);
}

#[test]
fn test_sequential_intermediate_output_from_all_other_selects_non_outputs() {
    let builder = three().output_from(["C"]).intermediate_from_others();
    let workflow = builder.build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["C"]);
    assert_eq!(ids(workflow.intermediate_executors()), ["A", "B"]);
}

#[test]
fn test_sequential_all_other_with_omitted_output_from_selects_all_intermediate() {
    let builder = SequentialBuilder::new([echo("A"), echo("B")]);
    let workflow = builder.intermediate_from_others().build().unwrap();
    assert_eq!(ids(workflow.output_executors()), [""; 0]);
    assert_eq!(ids(workflow.intermediate_executors()), ["A", "B"]);
}
