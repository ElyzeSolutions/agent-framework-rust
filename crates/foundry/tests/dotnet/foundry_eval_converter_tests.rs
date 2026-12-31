//! `FoundryEvalConverterTests.cs`: items and evaluators in the form of the service.

use agent_framework_core::types::{Content, JsonMap, Message, Role};
use agent_framework_evaluation::GeneratedEvaluatorRef;
use agent_framework_foundry::evals::EvaluatorSpec;
use agent_framework_testkit::Logs;
use serde_json::json;

use crate::evals::{Runs, converted, evaluate, item};

#[test]
fn convert_message_omits_non_image_attachments_and_empty_text() {
    let contents = vec![
        Content::text(""),
        Content::uri("https://example.test/notes.txt", Some("text/plain")).unwrap(),
        Content::data([1, 2], "application/octet-stream"),
        Content::text("Summarize the note"),
    ];
    let found = converted(vec![Message::new(Role::USER, contents)]);
    let text = json!({"type": "text", "text": "Summarize the note"});
    assert_eq!(found, [json!({"role": "user", "content": [text]})]);
}

#[test]
fn convert_message_tool_results_override_text_and_normalize_empty_result() {
    let mut empty = Content::function_call("call_title", "find", JsonMap::new());
    empty = Content::function_result(empty.as_function_call().unwrap().call_id.clone(), "");
    let contents = vec![
        Content::text("Looking up the title"),
        empty,
        Content::function_result("call_page", "Page 1"),
    ];
    let found = converted(vec![Message::new(Role::ASSISTANT, contents)]);
    let result = |id: &str, text: &str| {
        let content = json!([{"type": "tool_result", "tool_result": text}]);
        json!({"role": "tool", "tool_call_id": id, "content": content})
    };
    let expected = [result("call_title", ""), result("call_page", "Page 1")];
    assert_eq!(found, expected);
}

#[test]
fn convert_eval_item_with_context_includes_context_field() {
    let runs = Runs::good();
    let item = item().with_context("Some grounding context");
    evaluate(&runs.evals().build().unwrap(), &[item]).unwrap();
    assert_eq!(runs.rows()[0]["context"], "Some grounding context");
}

/// The fields of an item without any extra.
fn has(field: &str) -> bool {
    let runs = Runs::good();
    evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
    runs.rows()[0].get(field).is_some()
}

#[test]
fn convert_eval_item_without_context_omits_context_field() {
    assert!(!has("context"));
}

#[test]
fn convert_eval_item_without_expected_output_omits_ground_truth() {
    assert!(!has("ground_truth"));
}

/// How often the log warns about a missing expected output.
fn warnings(evaluators: Vec<EvaluatorSpec>, expected: Option<&str>) -> usize {
    let runs = Runs::good();
    let evals = runs.evals().evaluators(evaluators).build().unwrap();
    let item = match expected {
        Some(text) => item().with_expected_output(text),
        None => item(),
    };
    let logs = Logs::start();
    evaluate(&evals, &[item]).unwrap();
    let texts = logs.texts();
    let texts = texts.iter().filter(|it| it.contains("expected output"));
    texts.count()
}

#[test]
fn find_missing_ground_truth_evaluators_no_ground_truth_returns_similarity() {
    assert_eq!(
        warnings(vec!["similarity".into(), "relevance".into()], None),
        1
    );
}

#[test]
fn find_missing_ground_truth_evaluators_has_ground_truth_returns_empty() {
    assert_eq!(warnings(vec!["similarity".into()], Some("Hello")), 0);
}

#[test]
fn find_missing_ground_truth_evaluators_no_ground_truth_evaluators_returns_empty() {
    assert_eq!(
        warnings(vec!["relevance".into(), "coherence".into()], None),
        0
    );
}

#[test]
fn find_missing_ground_truth_evaluators_ignores_rubric_refs() {
    // The name of a rubric can be the name of an evaluator of the service.
    let rubric = GeneratedEvaluatorRef::new("similarity", "1");
    assert_eq!(warnings(vec![rubric.into(), "relevance".into()], None), 0);
}
