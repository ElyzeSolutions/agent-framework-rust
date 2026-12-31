//! Gates for one part of a rubric.

use agent_framework_evaluation::{EvalResults, EvalScoreResult, Gate, RubricScore};

use super::test_assert_score_at_least::results_of;

fn clarity(evaluator: &str, score: Option<i32>) -> EvalScoreResult {
    EvalScoreResult::new(evaluator, 0.5).with_dimensions(vec![RubricScore {
        id: "clarity".into(),
        score,
        applicable: score.is_some(),
        weight: 1,
        reason: String::new(),
    }])
}

fn one(score: EvalScoreResult) -> EvalResults {
    results_of(vec![vec![score]])
}

fn gate() -> Gate {
    Gate::dimension("clarity", 3.0)
}

#[test]
fn test_dimension_at_or_above_threshold_passes() {
    one(clarity("policy", Some(4))).ensure(&gate()).unwrap();
}

#[test]
fn test_dimension_below_threshold_raises() {
    one(clarity("policy", Some(2))).ensure(&gate()).unwrap_err();
}

#[test]
fn test_non_applicable_skipped_by_default() {
    one(clarity("policy", None)).ensure(&gate()).unwrap();
}

#[test]
fn test_require_applicable_raises_when_dimension_absent() {
    let results = one(EvalScoreResult::new("policy", 1.0));
    let error = results.ensure(&gate().must_apply()).unwrap_err();
    assert!(error.message().contains("not applicable"), "{error}");
}

#[test]
fn test_require_applicable_raises_when_filtered_evaluator_missing() {
    let gate = gate().evaluator("policy").must_apply();
    let error = one(clarity("other", Some(4))).ensure(&gate).unwrap_err();
    assert!(error.message().contains("not applicable"), "{error}");
}

#[test]
fn test_evaluator_filter_isolates_offenders() {
    let scores = vec![clarity("other", Some(1)), clarity("policy", Some(4))];
    let results = results_of(vec![scores]);
    results.ensure(&gate().evaluator("policy")).unwrap();
    results.ensure(&gate()).unwrap_err();
}
