//! Results and gates.

use agent_framework_evaluation::{
    EvalItemResult, EvalResults, EvalScoreResult, Gate, GeneratedEvaluatorRef, RubricScore,
};

fn one(score: EvalScoreResult) -> EvalResults {
    let item = EvalItemResult::from_scores("item-1", vec![score]);
    EvalResults::from_items("test", vec![item])
}

fn part(id: &str, score: Option<i32>) -> RubricScore {
    RubricScore {
        id: id.to_owned(),
        score,
        applicable: true,
        weight: 1,
        reason: String::new(),
    }
}

fn rubric(evaluator: &str, part: RubricScore) -> EvalScoreResult {
    EvalScoreResult::new(evaluator, 0.9).with_dimensions(vec![part])
}

fn error_of(results: &EvalResults, gate: &Gate) -> String {
    results.ensure(gate).unwrap_err().message().to_owned()
}

#[test]
fn assert_all_passed_with_report_and_sub_results_identifies_only_failing_agents() {
    let check = |passed| one(EvalScoreResult::new("check", 1.0).with_passed(passed));
    let mut results = EvalResults::new("workflow")
        .with_sub_result("forecast", check(true))
        .with_sub_result("summary", check(false));
    results.report_url = Some("https://example.com/evaluations/weather".into());
    let error = results
        .ensure_passed_or("Weather evaluation failed.")
        .unwrap_err();
    let text = error.message();
    assert!(text.starts_with("Weather evaluation failed."));
    assert!(text.contains("https://example.com/evaluations/weather"));
    assert!(text.contains("Failed: summary."));
    assert!(!text.contains("forecast"));
}

#[test]
fn agent_evaluation_results_numeric_metric_high_score_passes() {
    assert!(one(EvalScoreResult::new("relevance", 4.5)).all_passed());
}

#[test]
fn agent_evaluation_results_numeric_metric_with_failed_interpretation_fails() {
    let score = EvalScoreResult::new("relevance", 2.0).with_passed(false);
    assert!(!one(score).all_passed());
}

#[test]
fn agent_evaluation_results_numeric_metric_without_interpretation_passes() {
    assert!(one(EvalScoreResult::new("relevance", 2.0)).all_passed());
}

#[test]
fn generated_evaluator_ref_latest_produces_versionless_reference() {
    let latest = GeneratedEvaluatorRef::latest("policy-rubric").with_display_name("Policy");
    assert_eq!(latest.name, "policy-rubric");
    assert_eq!(latest.version, None);
    assert_eq!(latest.display_name.as_deref(), Some("Policy"));
}

#[test]
fn assert_dimension_score_at_least_applicable_null_score_reports_offender() {
    let results = one(rubric("writing", part("clarity", None)));
    let gate = Gate::dimension("clarity", 3.0)
        .evaluator("writing")
        .must_apply();
    let text = error_of(&results, &gate);
    assert!(text.contains("item-1/writing/clarity=none"), "{text}");
    assert!(!text.contains("not applicable"));
}

#[test]
fn assert_dimension_score_at_least_unknown_dimension_throws_when_dimension_data_exists() {
    let results = one(rubric("policy", part("clarity", Some(4))));
    let text = error_of(&results, &Gate::dimension("typo_dimension", 3.0));
    assert!(
        text.contains("Dimension 'typo_dimension' was not found"),
        "{text}"
    );
}

#[test]
fn assert_dimension_score_at_least_uses_matching_child_evaluator() {
    let scores = vec![
        rubric("writing", part("clarity", Some(4))),
        rubric("policy", part("clarity", Some(2))),
    ];
    let child =
        EvalResults::from_items("test", vec![EvalItemResult::from_scores("draft-1", scores)]);
    let top = EvalResults::new("workflow")
        .with_sub_result("empty", EvalResults::new("test"))
        .with_sub_result("writer", child);
    let gate = |id: &str, evaluator: &str| Gate::dimension(id, 3.0).evaluator(evaluator);
    top.ensure(&gate("clarity", "writing")).unwrap();
    let low = error_of(&top, &gate("clarity", "policy"));
    assert!(low.contains("draft-1/policy/clarity=2"), "{low}");
    assert!(!low.contains("not found"));
    let missing = error_of(&top, &gate("accuracy", "writing"));
    assert!(
        missing.contains("Dimension 'accuracy' was not found"),
        "{missing}"
    );
    assert!(missing.contains("evaluator 'writing'"), "{missing}");
}

#[test]
fn assert_no_failed_items_failed_or_errored_throws_with_statuses() {
    let items = vec![
        EvalItemResult::new("item-1", "fail"),
        EvalItemResult::new("item-2", "errored"),
    ];
    let results = EvalResults::from_items("test", items);
    assert_eq!((results.failed(), results.errored()), (1, 1));
    let error = results.ensure_no_failed_items().unwrap_err();
    assert!(error.message().contains("item-1:fail"));
    assert!(error.message().contains("item-2:errored"));
}

#[test]
fn assert_no_failed_items_summarizes_long_failure_list() {
    let items = (1..=8).map(|place| EvalItemResult::new(format!("example-{place}"), "fail"));
    let results = EvalResults::from_items("test", items.collect());
    let error = results.ensure_no_failed_items().unwrap_err();
    let text = error.message();
    assert!(text.contains("example-1:fail") && text.contains("example-5:fail"));
    assert!(!text.contains("example-6:fail"));
    assert!(text.contains("(+3 more)"), "{text}");
}
