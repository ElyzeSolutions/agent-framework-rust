use agent_framework_workflows::{
    Context, DataType, DataValue, Designation, EdgeGroup, Executor, GraphProblem, WorkflowBuilder,
    WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::helpers::{
    any_executor, build_problem, graph, ids, number_executor, output_executor, outputs, problem,
    silent_executor, text_aggregator, text_executor,
};
use crate::logs::logs_of;

fn multi_executor(id: &str) -> Executor {
    Executor::builder(id)
        .on(|text: String, ctx: Context<String>| async move {
            ctx.send(format!("String: {text}"));
            Ok(())
        })
        .on(|number: i64, ctx: Context<String>| async move {
            ctx.send(format!("Int: {number}"));
            Ok(())
        })
        .build()
        .unwrap()
}

fn single(source: &str, target: &str) -> EdgeGroup {
    EdgeGroup::single(source, target, None).unwrap()
}

fn all_logs(work: impl FnOnce()) -> String {
    logs_of(work).1.join("\n")
}

#[test]
fn test_valid_workflow_passes_validation() {
    let (one, two) = (text_executor("one"), text_executor("two"));
    assert!(WorkflowBuilder::new(&one).edge(&one, &two).build().is_ok());
}

#[test]
fn test_duplicate_executor_ids_fail_validation() {
    let (one, two) = (text_executor("dup"), number_executor("dup"));
    let (problem, text) = build_problem(WorkflowBuilder::new(&one).edge(&one, &two).build());
    let executor_id = "dup".to_owned();
    assert_eq!(problem, GraphProblem::ExecutorDuplication { executor_id });
    assert!(text.contains("Duplicate executor ID 'dup' detected in workflow."));
}

#[test]
fn test_edge_duplication_validation_fails() {
    let (one, two) = (text_executor("executor1"), text_executor("executor2"));
    let build = WorkflowBuilder::new(&one).edge(&one, &two).edge(&one, &two);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("executor1->executor2"));
    assert_eq!(problem.kind(), "EDGE_DUPLICATION");
}

#[test]
fn test_parameterized_output_to_bare_container_input_builds() {
    let producer = Executor::function(
        "producer",
        |text: String, ctx: Context<Vec<String>>| async move {
            ctx.send(vec![text]);
            Ok(())
        },
    )
    .unwrap();
    let consumer = Executor::function(
        "consumer",
        |texts: Vec<Value>, ctx: Context<(), Vec<Value>>| async move {
            ctx.output(texts);
            Ok(())
        },
    )
    .unwrap();
    let build = WorkflowBuilder::new(&producer).edge(&producer, &consumer);
    assert!(build.build().is_ok());
}

#[test]
fn test_type_compatibility_validation_fails() {
    let (text, number) = (text_executor("text"), number_executor("number"));
    let (problem, _) = build_problem(WorkflowBuilder::new(&text).edge(&text, &number).build());
    let GraphProblem::TypeCompatibility {
        source_id,
        target_id,
        ..
    } = &problem
    else {
        panic!("{problem}");
    };
    assert_eq!((&**source_id, &**target_id), ("text", "number"));
    assert_eq!(problem.kind(), "TYPE_COMPATIBILITY");
}

#[test]
fn test_type_compatibility_with_any_type_passes() {
    let (text, any) = (text_executor("text"), any_executor("any"));
    assert!(
        WorkflowBuilder::new(&text)
            .edge(&text, &any)
            .build()
            .is_ok()
    );
}

#[test]
fn test_type_compatibility_from_any_source_passes() {
    let (text, any) = (text_executor("text"), any_executor("any"));
    assert!(WorkflowBuilder::new(&any).edge(&any, &text).build().is_ok());
}

/// A type with a few allowed texts. On its way it is a text.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decision {
    Approve,
    Reject,
}

impl WorkflowData for Decision {
    fn data_type() -> DataType {
        DataType::named("string")
    }
}

#[test]
fn test_type_compatibility_from_literal_source_passes() {
    let decide = Executor::function(
        "decide",
        |text: String, ctx: Context<Decision>| async move {
            ctx.send(if text.is_empty() {
                Decision::Reject
            } else {
                Decision::Approve
            });
            Ok(())
        },
    )
    .unwrap();
    let text = text_executor("text");
    let build = WorkflowBuilder::new(&decide).edge(&decide, &text);
    assert!(build.build().is_ok());
    // A handler for texts can also read it.
    let approve = DataValue::new(Decision::Approve);
    assert_eq!(approve.get::<String>().as_deref(), Some("approve"));
    assert!(!DataValue::new("maybe".to_owned()).is::<Decision>());
}

#[test]
fn test_type_compatibility_with_no_output_types() {
    let (silent, text) = (silent_executor("silent"), text_executor("text"));
    let build = WorkflowBuilder::new(&silent).edge(&silent, &text);
    assert!(build.build().is_ok());
}

#[test]
fn test_multi_type_executor_compatibility() {
    let (text, multi) = (text_executor("text"), multi_executor("multi"));
    let build = WorkflowBuilder::new(&text).edge(&text, &multi);
    assert!(build.build().is_ok());
}

#[test]
fn test_graph_connectivity_unreachable_executors() {
    let [one, two, three] = ["executor1", "executor2", "executor3"].map(text_executor);
    let build = WorkflowBuilder::new(&one)
        .edge(&one, &two)
        .edge(&three, &two);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("unreachable") && text.contains("executor3"));
    assert_eq!(problem.kind(), "GRAPH_CONNECTIVITY");
}

#[test]
fn test_graph_connectivity_isolated_executors() {
    let [one, two, three] = ["executor1", "executor2", "executor3"].map(text_executor);
    let groups = vec![
        single("executor1", "executor2"),
        single("executor3", "executor3"),
    ];
    let graph = graph("executor1", &[&one, &two, &three], groups);
    let (problem, text) = problem(&graph.validate(&Designation::default()).unwrap_err());
    assert_eq!(problem.kind(), "GRAPH_CONNECTIVITY");
    assert!(text.contains("unreachable") && text.contains("executor3"));
}

#[test]
fn test_disconnected_start_executor_not_in_graph() {
    let [one, two, three] = ["executor1", "executor2", "executor3"].map(text_executor);
    let (problem, text) = build_problem(WorkflowBuilder::new(&three).edge(&one, &two).build());
    assert_eq!(problem.kind(), "GRAPH_CONNECTIVITY");
    assert!(
        text.contains(
            "The following executors are unreachable from the start executor 'executor3'"
        )
    );
}

#[test]
fn test_workflow_validation_error_base_class() {
    let edge_id = "a->b".to_owned();
    let problem = GraphProblem::EdgeDuplication { edge_id };
    assert!(problem.to_string().starts_with("[EDGE_DUPLICATION] "));
    assert!(problem.to_string().contains("a->b"));
}

#[test]
fn test_complex_workflow_validation() {
    let (one, two) = (text_executor("executor1"), multi_executor("executor2"));
    let (three, four) = (text_executor("executor3"), any_executor("executor4"));
    let build = WorkflowBuilder::new(&one)
        .edge(&one, &two)
        .edge(&two, &three)
        .edge(&two, &four)
        .edge(&three, &four);
    assert!(build.build().is_ok());
}

#[test]
fn test_direct_validation_function() {
    let [one, two, three] = ["executor1", "executor2", "executor3"].map(text_executor);
    let groups = || vec![single("executor1", "executor2")];
    let none = Designation::default();
    let good = graph("executor1", &[&one, &two], groups());
    assert!(good.validate(&none).is_ok());
    let bad = graph("executor3", &[&one, &two, &three], groups());
    let (problem, _) = problem(&bad.validate(&none).unwrap_err());
    assert_eq!(problem.kind(), "GRAPH_CONNECTIVITY");
}

#[test]
fn test_fan_out_validation() {
    let (source, one, two) = (text_executor("s"), text_executor("1"), any_executor("2"));
    let build = WorkflowBuilder::new(&source).fan_out(&source, [&one, &two]);
    assert!(build.build().is_ok());
}

#[test]
fn test_fan_in_validation() {
    let [start, one, two] = ["start", "source1", "source2"].map(text_executor);
    let target = text_aggregator("target");
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &one)
        .edge(&start, &two)
        .fan_in([&one, &two], &target);
    assert!(build.build().is_ok());
}

#[test]
fn test_chain_validation() {
    let (one, two, three) = (text_executor("1"), text_executor("2"), any_executor("3"));
    let build = WorkflowBuilder::new(&one).chain([&one, &two, &three]);
    assert!(build.build().is_ok());
}

#[test]
fn test_logging_for_missing_output_types() {
    let (silent, text) = (silent_executor("silent"), text_executor("text"));
    let logs = all_logs(|| {
        let build = WorkflowBuilder::new(&silent).edge(&silent, &text);
        assert!(build.build().is_ok());
    });
    assert!(logs.contains("WARN") && logs.contains("has no output types"));
    assert!(logs.contains("Consider adding types to the `Context`"));
}

#[test]
fn test_logging_for_missing_input_types() {
    let text = text_executor("text");
    let answers = Executor::builder("answers")
        .on_answer(|_: String, _: bool, _: Context| async { Ok(()) })
        .build()
        .unwrap();
    let logs = all_logs(|| {
        let build = WorkflowBuilder::new(&text).edge(&text, &answers);
        assert!(build.build().is_ok());
    });
    assert!(logs.contains("Executor 'answers' has no input types"));
}

#[test]
fn test_self_loop_detection_warning() {
    let one = text_executor("self_loop_executor");
    let logs = all_logs(|| {
        assert!(WorkflowBuilder::new(&one).edge(&one, &one).build().is_ok());
    });
    assert!(logs.contains("Self-loop detected"));
    assert!(logs.contains("may cause infinite recursion"));
}

#[test]
fn test_handler_validation_basic() {
    let (start, target) = (text_executor("start"), text_executor("target"));
    let logs = all_logs(|| {
        let build = WorkflowBuilder::new(&start).edge(&start, &target);
        assert!(build.build().is_ok());
    });
    assert!(!logs.contains("WARN"));
}

#[test]
fn test_dead_end_detection() {
    let (one, two) = (text_executor("executor1"), text_executor("executor2"));
    let logs = all_logs(|| {
        assert!(WorkflowBuilder::new(&one).edge(&one, &two).build().is_ok());
    });
    assert!(logs.contains("Dead-end executors detected"));
    assert!(logs.contains("['executor2']"));
    assert!(logs.contains("Verify these are intended as final nodes"));
}

#[test]
fn test_successful_type_compatibility_logging() {
    let (one, two) = (text_executor("executor1"), text_executor("executor2"));
    let logs = all_logs(|| {
        assert!(WorkflowBuilder::new(&one).edge(&one, &two).build().is_ok());
    });
    assert!(logs.contains("Type compatibility validated for edge"));
    assert!(logs.contains("Compatible type pairs: ['string -> string']"));
}

#[test]
fn test_multiple_dead_ends_detection() {
    let [one, two, three] = ["executor1", "executor2", "executor3"].map(text_executor);
    let logs = all_logs(|| {
        let build = WorkflowBuilder::new(&one)
            .edge(&one, &two)
            .edge(&one, &three);
        assert!(build.build().is_ok());
    });
    assert!(logs.contains("Dead-end executors detected"));
    assert!(logs.contains("['executor2', 'executor3']"));
}

#[test]
fn test_single_executor_workflow() {
    let one = text_executor("executor1");
    let logs = all_logs(|| assert!(WorkflowBuilder::new(&one).build().is_ok()));
    assert!(logs.contains("Dead-end executors detected"));
}

#[test]
fn test_enhanced_type_compatibility_error_details() {
    let (text, number) = (text_executor("text"), number_executor("number"));
    let (problem, message) =
        build_problem(WorkflowBuilder::new(&text).edge(&text, &number).build());
    assert!(message.contains("Source executor outputs types ['string']"));
    assert!(message.contains("target executor can only handle types ['integer']"));
    let GraphProblem::TypeCompatibility {
        source_types,
        target_types,
        ..
    } = problem
    else {
        panic!("{problem}");
    };
    assert_eq!(source_types, [String::data_type()]);
    assert_eq!(target_types, [i64::data_type()]);
}

#[test]
fn test_union_type_compatibility_validation() {
    let union = Executor::function(
        "union",
        |_: String, ctx: Context<(String, i64)>| async move {
            ctx.send("output".to_owned());
            ctx.send(1);
            Ok(())
        },
    )
    .unwrap();
    let text = text_executor("text");
    assert!(
        WorkflowBuilder::new(&union)
            .edge(&union, &text)
            .build()
            .is_ok()
    );
}

#[test]
fn test_generic_type_compatibility() {
    let output = Executor::function("out", |_: String, ctx: Context<Vec<String>>| async move {
        ctx.send(vec!["output".to_owned()]);
        Ok(())
    })
    .unwrap();
    let input = text_aggregator("in");
    let build = WorkflowBuilder::new(&output).edge(&output, &input);
    assert!(build.build().is_ok());
    // The same graph with a list of another type is wrong.
    let numbers = Executor::function("numbers", |_: Vec<i64>, _: Context| async { Ok(()) });
    let build = WorkflowBuilder::new(&output).edge(&output, numbers.unwrap());
    assert_eq!(build_problem(build.build()).0.kind(), "TYPE_COMPATIBILITY");
}

#[test]
fn test_validation_enum_usage() {
    let edge_id = "test->test".to_owned();
    let types = GraphProblem::TypeCompatibility {
        source_id: "source".to_owned(),
        target_id: "target".to_owned(),
        source_types: vec![String::data_type()],
        target_types: vec![i64::data_type()],
    };
    let connectivity = GraphProblem::Connectivity("test message".to_owned());
    let edge = GraphProblem::EdgeDuplication { edge_id };
    assert_eq!(edge.kind(), "EDGE_DUPLICATION");
    assert_eq!(types.kind(), "TYPE_COMPATIBILITY");
    assert_eq!(connectivity.kind(), "GRAPH_CONNECTIVITY");
}

#[test]
fn test_handler_ctx_none_is_allowed() {
    let (start, silent) = (text_executor("s"), silent_executor("n"));
    let build = WorkflowBuilder::new(&start).edge(&start, &silent);
    assert!(build.build().is_ok());
}

#[test]
fn test_handler_ctx_any_is_allowed_but_skips_type_checks() {
    let start = text_executor("s");
    let any = Executor::function("a", |_: String, _: Context<Value>| async { Ok(()) }).unwrap();
    let number = number_executor("n");
    let build = WorkflowBuilder::new(&start).chain([&start, &any, &number]);
    assert!(build.build().is_ok());
}

#[test]
fn test_output_validation_with_valid_output_executors() {
    let (one, two) = (output_executor("executor1"), output_executor("executor2"));
    let build = WorkflowBuilder::new(&one)
        .output_from([&two])
        .edge(&one, &two);
    let workflow = build.build().unwrap();
    assert_eq!(ids(workflow.output_executors()), ["executor2"]);
}

#[test]
fn test_output_validation_with_multiple_valid_output_executors() {
    let [one, two, three] = ["executor1", "executor2", "executor3"].map(output_executor);
    let workflow = WorkflowBuilder::new(&one)
        .output_from([&one, &three])
        .edge(&one, &two)
        .edge(&two, &three)
        .build()
        .unwrap();
    assert_eq!(ids(workflow.output_executors()), ["executor1", "executor3"]);
}

/// Checks a graph of two executors with these outputs.
fn output_problem(second: &Executor, chosen: &[&str]) -> (GraphProblem, String) {
    let one = output_executor("executor1");
    let groups = vec![single("executor1", second.id())];
    let graph = graph("executor1", &[&one, second], groups);
    problem(&graph.validate(&outputs(chosen)).unwrap_err())
}

#[test]
fn test_output_validation_fails_for_nonexistent_executor() {
    let two = output_executor("executor2");
    let (problem, text) = output_problem(&two, &["nonexistent_executor"]);
    assert!(text.contains("'nonexistent_executor' is not present in the workflow graph"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_fails_for_executor_without_output_types() {
    let (one, silent) = (output_executor("executor1"), silent_executor("no_output"));
    let build = WorkflowBuilder::new(&one)
        .output_from([&silent])
        .edge(&one, &silent);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("'no_output' must have output types defined"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_empty_explicit_designation_fails() {
    let (one, two) = (output_executor("executor1"), output_executor("executor2"));
    let none: [&Executor; 0] = [];
    let build = WorkflowBuilder::new(&one)
        .output_from(none)
        .edge(&one, &two);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("at least one output or intermediate executor"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_with_valid_intermediate_executors() {
    let (one, two) = (output_executor("executor1"), output_executor("executor2"));
    let build = WorkflowBuilder::new(&one)
        .intermediate_from([&one])
        .edge(&one, &two);
    let workflow = build.build().unwrap();
    assert_eq!(ids(workflow.intermediate_executors()), ["executor1"]);
    assert!(workflow.designation().is_intermediate("executor1"));
    assert!(!workflow.designation().is_output("executor2"));
}

#[test]
fn test_output_validation_fails_for_designation_overlap() {
    let one = output_executor("executor1");
    let build = WorkflowBuilder::new(&one)
        .output_from([&one])
        .intermediate_from([&one]);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("both output and intermediate"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_fails_for_duplicate_designation() {
    let one = output_executor("executor1");
    let build = WorkflowBuilder::new(&one).output_from([&one, &one]);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("Duplicate output executor designation"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_fails_for_unknown_intermediate_executor() {
    let [one, two, missing] = ["executor1", "executor2", "missing"].map(output_executor);
    let build = WorkflowBuilder::new(&one)
        .intermediate_from([&missing])
        .edge(&one, &two);
    let (problem, text) = build_problem(build.build());
    assert!(text.contains("'missing' is not present in the workflow graph"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_with_direct_validate_workflow_graph() {
    let (one, two) = (output_executor("executor1"), output_executor("executor2"));
    let groups = vec![single("executor1", "executor2")];
    let good = graph("executor1", &[&one, &two], groups);
    assert!(good.validate(&outputs(&["executor2"])).is_ok());
    let (problem, text) = output_problem(&two, &["nonexistent"]);
    assert!(text.contains("not present in the workflow graph"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_with_no_output_types_via_direct_validation() {
    let (problem, text) = output_problem(&silent_executor("no_output"), &["no_output"]);
    assert!(text.contains("must have output types defined"));
    assert_eq!(problem.kind(), "OUTPUT_VALIDATION");
}

#[test]
fn test_output_validation_partial_invalid_list() {
    let two = output_executor("executor2");
    let (_, text) = output_problem(&two, &["executor2", "nonexistent"]);
    assert!(text.contains("'nonexistent' is not present in the workflow graph"));
}

#[test]
fn test_output_validation_type_enum_value() {
    let problem = GraphProblem::Outputs("text".to_owned());
    assert_eq!(problem.to_string(), "[OUTPUT_VALIDATION] text");
}
