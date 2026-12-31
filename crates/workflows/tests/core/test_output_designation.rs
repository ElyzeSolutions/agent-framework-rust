use agent_framework_core::types::Message;
use agent_framework_workflows::{Context, Designation, Executor, WorkflowBuilder, Yielded};

use crate::helpers::{build_problem, output_executor, outputs};

fn emit_one() -> Executor {
    let handler = |_: Vec<Message>, ctx: Context<(), String>| async move {
        ctx.output("hello".to_owned());
        Ok(())
    };
    Executor::function("_emit_one", handler).unwrap()
}

#[test]
fn test_omitted_selection_designation_marks_every_executor_as_terminal() {
    let designation = Designation::default();
    assert_eq!(designation.outputs, None);
    assert!(designation.is_output("anything") && designation.is_output("else"));
    assert_eq!(designation.classify("anything"), Some(Yielded::Output));
}

#[test]
fn test_strict_empty_designation_marks_no_executor_as_terminal() {
    let designation = outputs(&[]);
    assert!(!designation.is_output("anything") && !designation.is_output("else"));
    assert_eq!(designation.classify("anything"), None);
}

#[test]
fn test_strict_designated_set_only_terminal_for_members() {
    let designation = Designation {
        intermediates: ["gamma".to_owned()].into(),
        ..outputs(&["alpha", "beta"])
    };
    assert!(designation.is_output("alpha") && designation.is_output("beta"));
    assert!(!designation.is_output("gamma") && designation.is_intermediate("gamma"));
    assert_eq!(designation.classify("alpha"), Some(Yielded::Output));
    assert_eq!(designation.classify("gamma"), Some(Yielded::Intermediate));
    assert_eq!(designation.classify("delta"), None);
}

#[test]
fn test_is_terminal_executor_omitted_selection_returns_true_for_any_id() {
    let workflow = WorkflowBuilder::new(emit_one()).build().unwrap();
    assert!(workflow.designation().is_output("_emit_one"));
    assert!(workflow.designation().is_output("anything-else"));
}

#[test]
fn test_is_intermediate_executor_explicit_list_returns_true_only_for_designated() {
    let one = emit_one();
    let build = WorkflowBuilder::new(&one).intermediate_from([&one]);
    let workflow = build.build().unwrap();
    let designation = workflow.designation();
    assert!(!designation.is_output("_emit_one") && !designation.is_output("nope"));
    assert!(designation.is_intermediate("_emit_one"));
    assert!(!designation.is_intermediate("nope"));
}

#[test]
fn test_is_terminal_executor_strict_list_returns_true_only_for_designated() {
    let (one, downstream) = (emit_one(), output_executor("_downstream"));
    let build = WorkflowBuilder::new(&one)
        .output_from([&one])
        .edge(&one, &downstream);
    let workflow = build.build().unwrap();
    assert!(workflow.designation().is_output("_emit_one"));
    assert!(!workflow.designation().is_output("_downstream"));
}

#[test]
fn test_get_output_executors_throws_when_designation_references_missing_executor() {
    // A workflow with a missing executor cannot exist: the builder finds it first.
    let build = WorkflowBuilder::new(emit_one()).output_from([output_executor("missing")]);
    let (_, text) = build_problem(build.build());
    assert!(text.contains("Output executor 'missing' is not present"));
}

#[test]
fn test_get_intermediate_executors_throws_when_designation_references_missing_executor() {
    let none: [Executor; 0] = [];
    let build = WorkflowBuilder::new(emit_one())
        .output_from(none)
        .intermediate_from([output_executor("missing")]);
    let (_, text) = build_problem(build.build());
    assert!(text.contains("Intermediate executor 'missing' is not present"));
}
