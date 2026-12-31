//! The test that no item failed.

use agent_framework_evaluation::{EvalItemResult, EvalResults};

fn results_of(items: &[(&str, &'static str)]) -> EvalResults {
    let items = items
        .iter()
        .map(|(id, status)| EvalItemResult::new(*id, *status));
    EvalResults::from_items("test", items.collect())
}

#[test]
fn test_all_passing_does_not_raise() {
    results_of(&[("a", "pass"), ("b", "pass")])
        .ensure_no_failed_items()
        .unwrap();
}

#[test]
fn test_failed_and_errored_items_raise_with_statuses() {
    let results = results_of(&[("ok", "pass"), ("bad", "fail"), ("boom", "error")]);
    let error = results.ensure_no_failed_items().unwrap_err();
    assert!(error.message().contains("bad:fail"), "{error}");
    assert!(error.message().contains("boom:error"), "{error}");
}

#[test]
fn test_recursion_into_sub_results() {
    let parent = results_of(&[("a", "pass")])
        .with_sub_result("sub_executor", results_of(&[("sub-bad", "fail")]));
    let error = parent.ensure_no_failed_items().unwrap_err();
    assert!(error.message().contains("sub-bad:fail"), "{error}");
}
