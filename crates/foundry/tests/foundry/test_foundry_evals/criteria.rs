//! The evaluators of a run and the fields that they read.

use agent_framework_core::types::ErrorKind;
use agent_framework_evaluation::{EvalContext, EvalItem, GeneratedEvaluatorRef};
use agent_framework_foundry::FoundryEvals;
use agent_framework_foundry::evals::{EvaluatorSpec, TraceSelection, builtin};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::evals::{Runs, criteria_for, evaluate, item, tool};
use crate::requests::{list, run};

/// All names of [`builtin`].
const ALL: [&str; 19] = [
    builtin::INTENT_RESOLUTION,
    builtin::TASK_ADHERENCE,
    builtin::TASK_COMPLETION,
    builtin::TASK_NAVIGATION_EFFICIENCY,
    builtin::TOOL_CALL_ACCURACY,
    builtin::TOOL_SELECTION,
    builtin::TOOL_INPUT_ACCURACY,
    builtin::TOOL_OUTPUT_UTILIZATION,
    builtin::TOOL_CALL_SUCCESS,
    builtin::COHERENCE,
    builtin::FLUENCY,
    builtin::RELEVANCE,
    builtin::GROUNDEDNESS,
    builtin::RESPONSE_COMPLETENESS,
    builtin::SIMILARITY,
    builtin::VIOLENCE,
    builtin::SEXUAL,
    builtin::SELF_HARM,
    builtin::HATE_UNFAIRNESS,
];

const AGENT: [&str; 4] = [
    "task_adherence",
    "intent_resolution",
    "task_completion",
    "task_navigation_efficiency",
];

const TOOLS: [&str; 5] = [
    "tool_call_accuracy",
    "tool_selection",
    "tool_input_accuracy",
    "tool_output_utilization",
    "tool_call_success",
];

fn resolve(name: &str) -> String {
    EvaluatorSpec::from(name).service_name().unwrap()
}

fn specs(names: &[&str]) -> Vec<EvaluatorSpec> {
    names.iter().map(|&name| name.into()).collect()
}

fn with_tool() -> EvalItem {
    item().with_tools([tool("search")])
}

fn rubric() -> EvaluatorSpec {
    GeneratedEvaluatorRef::new("my-rubric", "1").into()
}

/// The criteria of a run whose data has no fields of the program.
fn without_mapping(evaluator: EvaluatorSpec) -> Value {
    let runs = Runs::good();
    let evals = runs.evals().evaluator(evaluator).build().unwrap();
    let selection = TraceSelection {
        response_ids: vec!["resp_1".to_owned()],
        ..TraceSelection::default()
    };
    run(evals.evaluate_traces(&selection, &EvalContext::default())).unwrap();
    list(&runs.definition()["testing_criteria"]).remove(0)
}

mod test_resolve_evaluator {
    use super::*;

    #[test]
    fn test_short_name() {
        assert_eq!(resolve("relevance"), "builtin.relevance");
        assert_eq!(resolve("tool_call_accuracy"), "builtin.tool_call_accuracy");
        assert_eq!(resolve("violence"), "builtin.violence");
    }

    #[test]
    fn test_already_qualified() {
        assert_eq!(resolve("builtin.relevance"), "builtin.relevance");
        let logs = Logs::start();
        assert_eq!(resolve("builtin.custom"), "builtin.custom");
        assert_eq!(logs.texts().len(), 1);
    }

    #[test]
    fn test_unknown_raises() {
        let error = EvaluatorSpec::from("bogus").service_name().unwrap_err();
        assert!(error.message().contains("Unknown evaluator 'bogus'"));
        // The program sees the mistake before it pays for an answer.
        let error = Runs::good().evals().evaluator("bogus").build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

mod test_build_testing_criteria {
    use super::*;

    const MESSAGES: [&str; 2] = ["{{item.query_messages}}", "{{item.response_messages}}"];
    const TEXTS: [&str; 2] = ["{{item.query}}", "{{item.response}}"];

    fn reads(criterion: &Value) -> [&str; 2] {
        ["query", "response"].map(|key| criterion["data_mapping"][key].as_str().unwrap())
    }

    #[test]
    fn test_without_data_mapping() {
        let found = without_mapping("relevance".into());
        let expected = json!({
            "type": "azure_ai_evaluator",
            "name": "relevance",
            "evaluator_name": "builtin.relevance",
            "initialization_parameters": {"deployment_name": "gpt-4o"},
        });
        assert_eq!(found, expected);
    }

    #[test]
    fn test_with_data_mapping() {
        let found = criteria_for(specs(&["relevance", "groundedness"]), item());
        let texts = json!({"query": TEXTS[0], "response": TEXTS[1]});
        assert_eq!(found[0]["data_mapping"], texts);
        assert_eq!(found[1]["data_mapping"]["context"], "{{item.context}}");
        assert_eq!(found[1]["data_mapping"].get("conversation"), None);
    }

    #[test]
    fn test_tool_evaluator_includes_tool_definitions() {
        let found = criteria_for(specs(&["relevance", "tool_call_accuracy"]), with_tool());
        assert_eq!(reads(&found[0]), TEXTS);
        assert_eq!(found[0]["data_mapping"].get("tool_definitions"), None);
        assert_eq!(reads(&found[1]), MESSAGES);
        let tools = &found[1]["data_mapping"]["tool_definitions"];
        assert_eq!(tools, "{{item.tool_definitions}}");
    }

    #[test]
    fn test_agent_evaluators_use_message_arrays() {
        for criterion in criteria_for(specs(&AGENT), item()) {
            assert_eq!(reads(&criterion), MESSAGES);
            assert_eq!(criterion["data_mapping"].get("tool_definitions"), None);
        }
    }

    #[test]
    fn test_agent_evaluators_include_tool_definitions_when_tools_present() {
        for criterion in criteria_for(specs(&AGENT), with_tool()) {
            let tools = &criterion["data_mapping"]["tool_definitions"];
            assert_eq!(tools, "{{item.tool_definitions}}");
        }
    }

    #[test]
    fn test_quality_evaluators_use_strings() {
        for criterion in criteria_for(specs(&["coherence", "relevance", "fluency"]), item()) {
            assert_eq!(reads(&criterion), TEXTS);
        }
    }

    #[test]
    fn test_similarity_includes_ground_truth() {
        let found = criteria_for(specs(&["similarity"]), item().with_expected_output("Hello"));
        let truth = &found[0]["data_mapping"]["ground_truth"];
        assert_eq!(truth, "{{item.ground_truth}}");
    }

    #[test]
    fn test_all_tool_evaluators_include_tool_definitions() {
        let found = criteria_for(specs(&TOOLS), with_tool());
        assert_eq!(found.len(), 5);
        for criterion in found {
            assert!(criterion["data_mapping"]["tool_definitions"].is_string());
        }
    }

    #[test]
    fn test_generated_evaluator_ref_pinned_version() {
        let expected = json!({
            "type": "azure_ai_evaluator",
            "name": "my-rubric",
            "evaluator_name": "my-rubric",
            "evaluator_version": "1",
            "initialization_parameters": {"deployment_name": "gpt-4o"},
            "data_mapping": {"query": MESSAGES[0], "response": MESSAGES[1]},
        });
        assert_eq!(criteria_for(vec![rubric()], item()), [expected]);
    }

    #[test]
    fn test_generated_evaluator_ref_display_name_used_as_short() {
        let rubric = GeneratedEvaluatorRef::new("my-rubric", "2").with_display_name("My Rubric");
        let found = without_mapping(rubric.into());
        assert_eq!(found["name"], "My Rubric");
        assert_eq!(found["evaluator_name"], "my-rubric");
    }

    #[test]
    fn test_generated_evaluator_ref_tool_definitions_added() {
        let found = criteria_for(vec![rubric()], with_tool());
        let tools = &found[0]["data_mapping"]["tool_definitions"];
        assert_eq!(tools, "{{item.tool_definitions}}");
    }

    #[test]
    fn test_generated_evaluator_ref_unpinned_warns() {
        let logs = Logs::start();
        let found = without_mapping(GeneratedEvaluatorRef::latest("my-rubric").into());
        assert_eq!(found.get("evaluator_version"), None);
        let is_told = |text: &String| text.contains("no pinned version");
        assert!(logs.texts().iter().any(is_told));
    }

    #[test]
    fn test_generated_evaluator_ref_mixed_with_builtins() {
        let all = vec!["relevance".into(), rubric(), "task_adherence".into()];
        let found = criteria_for(all, item());
        let of = |key: &str| found.iter().map(|it| it[key].clone()).collect::<Vec<_>>();
        assert_eq!(of("name"), ["relevance", "my-rubric", "task_adherence"]);
        let names = ["builtin.relevance", "my-rubric", "builtin.task_adherence"];
        assert_eq!(of("evaluator_name"), names);
    }
}

mod test_build_item_schema {
    use super::*;

    fn schema(item: EvalItem) -> Value {
        let runs = Runs::good();
        evaluate(&runs.evals().build().unwrap(), &[item]).unwrap();
        runs.definition()["data_source_config"]["item_schema"].take()
    }

    fn extra(item: EvalItem) -> Vec<String> {
        let schema = schema(item);
        let names = schema["properties"].as_object().unwrap().keys();
        let known = ["query", "response", "query_messages", "response_messages"];
        let extra = names.filter(|name| !known.contains(&name.as_str()));
        let mut extra: Vec<_> = extra.cloned().collect();
        extra.sort();
        extra
    }

    #[test]
    fn test_without_context() {
        assert_eq!(schema(item())["required"], json!(["query", "response"]));
        assert_eq!(extra(item()), [""; 0]);
    }

    #[test]
    fn test_with_context() {
        assert_eq!(extra(item().with_context("Facts")), ["context"]);
    }

    #[test]
    fn test_with_tools() {
        assert_eq!(extra(with_tool()), ["tool_definitions"]);
    }

    #[test]
    fn test_with_ground_truth() {
        let found = extra(item().with_expected_output("Hello"));
        assert_eq!(found, ["ground_truth"]);
    }

    #[test]
    fn test_with_context_and_tools() {
        let found = extra(with_tool().with_context("Facts"));
        assert_eq!(found, ["context", "tool_definitions"]);
    }
}

mod test_evaluators {
    use super::*;

    #[test]
    fn test_constants_resolve() {
        assert_eq!(resolve(builtin::RELEVANCE), "builtin.relevance");
        let name = resolve(builtin::TOOL_CALL_ACCURACY);
        assert_eq!(name, "builtin.tool_call_accuracy");
        assert_eq!(resolve(builtin::VIOLENCE), "builtin.violence");
        let name = resolve(builtin::INTENT_RESOLUTION);
        assert_eq!(name, "builtin.intent_resolution");
    }

    #[test]
    fn test_all_constants_are_valid() {
        for name in ALL {
            assert_eq!(resolve(name), format!("builtin.{name}"));
        }
    }
}

/// The complete names of the evaluators that a run uses.
fn used(chosen: &[&str], item: EvalItem) -> Vec<String> {
    let found = criteria_for(specs(chosen), item);
    let names = found
        .iter()
        .map(|it| it["name"].as_str().unwrap().to_owned());
    names.collect()
}

const DEFAULT: [&str; 3] = ["relevance", "coherence", "task_adherence"];

mod test_resolve_default_evaluators {
    use super::*;

    #[test]
    fn test_explicit_evaluators_passthrough() {
        assert_eq!(used(&["violence"], item()), ["violence"]);
    }

    #[test]
    fn test_none_gives_defaults() {
        assert_eq!(used(&[], item()), DEFAULT);
    }

    #[test]
    fn test_none_with_tool_items_adds_tool_eval() {
        let found = used(&[], with_tool());
        assert_eq!(found[..3], DEFAULT);
        assert_eq!(found[3..], ["tool_call_accuracy"]);
    }

    #[test]
    fn test_explicit_evaluators_ignore_tool_items() {
        assert_eq!(used(&["relevance"], with_tool()), ["relevance"]);
    }
}

fn refused(names: &[&str]) {
    let runs = Runs::good();
    let evals = runs.evals().evaluators(names.iter().copied()).build();
    let error = evaluate(&evals.unwrap(), &[item()]).unwrap_err();
    assert!(error.message().contains("require tool definitions"));
    assert_eq!(runs.requests().len(), 0);
}

mod test_filter_tool_evaluators {
    use super::*;

    const BOTH: [&str; 2] = ["relevance", "tool_call_accuracy"];

    #[test]
    fn test_keeps_tool_evaluators_when_items_have_tools() {
        assert_eq!(used(&BOTH, with_tool()), BOTH);
    }

    #[test]
    fn test_removes_tool_evaluators_when_no_tools() {
        assert_eq!(used(&BOTH, item()), ["relevance"]);
    }

    #[test]
    fn test_raises_when_all_filtered() {
        refused(&["tool_call_accuracy", "tool_selection"]);
    }

    #[test]
    fn test_preserves_generated_ref_when_no_tools() {
        let all = vec!["relevance".into(), rubric(), "tool_call_accuracy".into()];
        let found = criteria_for(all, item());
        let names: Vec<_> = found.iter().map(|it| &it["name"]).collect();
        assert_eq!(names, ["relevance", "my-rubric"]);
    }

    #[test]
    fn test_generated_ref_alone_does_not_raise() {
        assert_eq!(criteria_for(vec![rubric()], item()).len(), 1);
    }
}

mod test_filter_tool_evaluators_raises {
    use super::*;

    #[test]
    fn test_all_tool_evaluators_no_tools_raises() {
        refused(&["builtin.tool_call_accuracy", "builtin.tool_selection"]);
    }
}

/// Rust has one table with the name and the kind of each evaluator, so no list can name an evaluator that the others do not know.
mod test_evaluator_set_consistency {
    use super::*;

    fn known(names: &[&str]) {
        assert!(names.iter().all(|name| ALL.contains(name)));
        let evals = FoundryEvals::builder().evaluators(names.iter().copied());
        let evals = evals.project(Runs::good().project()).model("m");
        assert!(evals.build().is_ok());
    }

    #[test]
    fn test_agent_evaluators_subset() {
        known(&AGENT);
    }

    #[test]
    fn test_tool_evaluators_subset() {
        known(&TOOLS);
    }
}
