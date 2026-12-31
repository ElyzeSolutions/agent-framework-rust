//! Gates for scores.

use agent_framework_evaluation::{EvalItemResult, EvalResults, EvalScoreResult, Gate, ItemStatus};

/// One item for each list of scores.
pub(super) fn results_of(scores: Vec<Vec<EvalScoreResult>>) -> EvalResults {
    let items = scores.into_iter().enumerate().map(|(place, scores)| {
        EvalItemResult::new(format!("item-{place}"), ItemStatus::PASS).with_scores(scores)
    });
    EvalResults::from_items("test", items.collect())
}

fn one(name: &str, score: f64) -> EvalResults {
    results_of(vec![vec![EvalScoreResult::new(name, score)]])
}

fn relevance(scores: &[f64]) -> EvalResults {
    let scores = scores.iter();
    results_of(
        scores
            .map(|it| vec![EvalScoreResult::new("relevance", *it)])
            .collect(),
    )
}

fn error_of(results: &EvalResults, gate: &Gate) -> String {
    results.ensure(gate).unwrap_err().message().to_owned()
}

#[test]
fn test_all_above_threshold_passes() {
    relevance(&[0.9, 0.85]).ensure(&Gate::score(0.8)).unwrap();
}

#[test]
fn test_below_threshold_raises_with_offenders() {
    let text = error_of(&relevance(&[0.4, 0.9]), &Gate::score(0.5));
    assert!(text.contains("item-0/relevance=0.400"), "{text}");
}

#[test]
fn test_evaluator_filter_isolates_offenders() {
    let scores = [("other", 0.1), ("relevance", 0.95)];
    let scores = scores.map(|(name, score)| EvalScoreResult::new(name, score));
    let results = results_of(vec![scores.into()]);
    results
        .ensure(&Gate::score(0.8).evaluator("relevance"))
        .unwrap();
}

#[test]
fn test_recursion_into_sub_results() {
    let parent = relevance(&[0.9]).with_sub_result("sub_executor", relevance(&[0.2]));
    assert!(error_of(&parent, &Gate::score(0.5)).contains("0.200"));
}

#[test]
fn test_evaluator_filter_missing_evaluator_raises() {
    let scores = ["judge", "relevance"].map(|name| EvalScoreResult::new(name, 0.9));
    let results = results_of(vec![scores.into()]);
    let text = error_of(&results, &Gate::score(0.8).evaluator("judeg"));
    assert_eq!(
        text,
        "No scores found for evaluator 'judeg'. Available evaluator(s): judge, relevance"
    );
}

#[test]
fn test_evaluator_filter_empty_scores_raises() {
    let gate = Gate::score(0.8).evaluator("relevance");
    let text = error_of(&results_of(vec![vec![]]), &gate);
    assert_eq!(
        text,
        "No scores found for evaluator 'relevance'. Available evaluator(s): none"
    );
}

#[test]
fn test_evaluator_filter_custom_msg_on_missing_evaluator() {
    let gate = Gate::score(0.8)
        .evaluator("missing")
        .message("Custom message");
    assert_eq!(error_of(&one("judge", 0.9), &gate), "Custom message");
}

#[test]
fn test_evaluator_filter_matches_in_sub_results() {
    let parent = one("parent_eval", 0.9).with_sub_result("sub", one("sub_eval", 0.85));
    parent
        .ensure(&Gate::score(0.8).evaluator("sub_eval"))
        .unwrap();
}

#[test]
fn test_nan_score_raises() {
    let text = error_of(&relevance(&[f64::NAN]), &Gate::score(0.5));
    assert!(text.contains("relevance=NaN"), "{text}");
}
