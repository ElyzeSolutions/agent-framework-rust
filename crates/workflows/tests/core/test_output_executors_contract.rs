use agent_framework_core::types::{Message, Result};
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder, WorkflowEvent};
use futures_util::StreamExt as _;

use crate::helpers::{build_problem, ids};
use crate::logs::logs_of;

fn start() -> Executor {
    let handler = |_: Vec<Message>, ctx: Context<String, String>| async move {
        ctx.output("from-start".to_owned());
        ctx.send("downstream".to_owned());
        Ok(())
    };
    Executor::function("_start", handler).unwrap()
}

fn downstream() -> Executor {
    let handler = |_: String, ctx: Context<(), String>| async move {
        ctx.output("from-downstream".to_owned());
        Ok(())
    };
    Executor::function("_downstream", handler).unwrap()
}

/// `choose` gets the builder and the last executor.
fn workflow(choose: impl FnOnce(WorkflowBuilder, &Executor) -> WorkflowBuilder) -> Workflow {
    let (start, downstream) = (start(), downstream());
    let build = WorkflowBuilder::new(&start).edge(&start, &downstream);
    choose(build, &downstream).build().unwrap()
}

/// Runs and gives the outputs and the outputs of the middle.
async fn yields(workflow: Workflow) -> (Vec<String>, Vec<String>) {
    let result = workflow.run(vec![Message::user("hi")]).await.unwrap();
    (result.outputs(), result.intermediate_outputs())
}

const BOTH: [&str; 2] = ["from-start", "from-downstream"];
const NONE: [&str; 0] = [];
const NO_EXECUTOR: [&Executor; 0] = [];

#[test]
fn test_designation_unset_does_not_warn() {
    let (_, logs) = logs_of(|| WorkflowBuilder::new(start()).build().unwrap());
    assert!(!logs.iter().any(|line| line.contains("WARN")), "{logs:?}");
}

#[tokio::test]
async fn test_designation_unset_preserves_compatibility_all_output_behavior() {
    let (outputs, middle) = yields(workflow(|build, _| build)).await;
    assert_eq!(outputs, BOTH);
    assert_eq!(middle, NONE);
}

#[tokio::test]
async fn test_output_from_all_emits_all_outputs_without_omitted_selection_warning() {
    let (outputs, middle) = yields(workflow(|build, _| build.output_from_all())).await;
    assert_eq!(outputs, BOTH);
    assert_eq!(middle, NONE);
}

#[tokio::test]
async fn test_output_from_all_with_empty_intermediate_list_is_valid() {
    let workflow = workflow(|build, _| build.output_from_all().intermediate_from(NO_EXECUTOR));
    let (outputs, middle) = yields(workflow).await;
    assert_eq!(outputs, BOTH);
    assert_eq!(middle, NONE);
}

#[tokio::test]
async fn test_intermediate_output_from_all_other_marks_non_outputs_as_intermediate() {
    let workflow = workflow(|build, last| build.output_from([last]).intermediate_from_others());
    let (outputs, middle) = yields(workflow).await;
    assert_eq!(outputs, ["from-downstream"]);
    assert_eq!(middle, ["from-start"]);
}

#[tokio::test]
async fn test_all_other_streaming_events_mark_non_outputs_as_intermediate() {
    let workflow = workflow(|build, last| build.output_from([last]).intermediate_from_others());
    let events = workflow.run(vec![Message::user("hi")]).stream();
    let events: Result<Vec<WorkflowEvent>> = events.collect::<Vec<_>>().await.into_iter().collect();
    let mut found = Vec::new();
    for event in events.unwrap() {
        if let WorkflowEvent::Output { .. } | WorkflowEvent::Intermediate { .. } = &event {
            let text: String = event.data().unwrap().get().unwrap();
            found.push((event.name().to_owned(), text));
        }
    }
    let expected = [
        ("intermediate", "from-start"),
        ("output", "from-downstream"),
    ];
    assert_eq!(found, expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
}

#[test]
fn test_all_other_expands_to_concrete_intermediate_executor_selection_at_build_time() {
    let workflow = workflow(|build, last| build.output_from([last]).intermediate_from_others());
    assert_eq!(ids(workflow.output_executors()), ["_downstream"]);
    assert_eq!(ids(workflow.intermediate_executors()), ["_start"]);
    assert!(workflow.designation().is_intermediate("_start"));
    assert!(!workflow.designation().is_intermediate("_downstream"));
}

#[tokio::test]
async fn test_all_other_with_omitted_output_from_emits_only_intermediate_outputs() {
    let (outputs, middle) = yields(workflow(|build, _| build.intermediate_from_others())).await;
    assert_eq!(outputs, NONE);
    assert_eq!(middle, BOTH);
}

#[tokio::test]
async fn test_all_other_with_empty_output_from_emits_only_intermediate_outputs() {
    let build = |build: WorkflowBuilder, _: &Executor| {
        build.output_from(NO_EXECUTOR).intermediate_from_others()
    };
    let (outputs, middle) = yields(workflow(build)).await;
    assert_eq!(outputs, NONE);
    assert_eq!(middle, BOTH);
}

#[tokio::test]
async fn test_all_other_with_output_from_all_expands_to_empty_intermediate_selection() {
    let workflow = workflow(|build, _| build.output_from_all().intermediate_from_others());
    let (outputs, middle) = yields(workflow).await;
    assert_eq!(outputs, BOTH);
    assert_eq!(middle, NONE);
}

#[tokio::test]
async fn test_intermediate_output_from_all_routes_every_yield_to_intermediate() {
    let (outputs, middle) = yields(workflow(|build, _| build.intermediate_from_all())).await;
    assert_eq!(outputs, NONE);
    assert_eq!(middle, BOTH);
}

#[test]
fn test_explicit_designation_with_executor_does_not_warn() {
    let start = start();
    let builds: [fn(WorkflowBuilder, &Executor) -> WorkflowBuilder; 3] = [
        |build, one| build.output_from([one]),
        |build, one| build.intermediate_from([one]),
        |build, one| build.output_from(NO_EXECUTOR).intermediate_from([one]),
    ];
    for choose in builds {
        let build = choose(WorkflowBuilder::new(&start), &start);
        let (_, logs) = logs_of(|| build.build().unwrap());
        assert!(!logs.iter().any(|line| line.contains("WARN")), "{logs:?}");
    }
}

#[test]
fn test_empty_explicit_designation_fails() {
    let builds: [fn(WorkflowBuilder) -> WorkflowBuilder; 3] = [
        |build| build.output_from(NO_EXECUTOR),
        |build| build.intermediate_from(NO_EXECUTOR),
        |build| {
            build
                .output_from(NO_EXECUTOR)
                .intermediate_from(NO_EXECUTOR)
        },
    ];
    for choose in builds {
        let (_, text) = build_problem(choose(WorkflowBuilder::new(start())).build());
        assert!(text.contains("at least one output or intermediate executor"));
    }
}
