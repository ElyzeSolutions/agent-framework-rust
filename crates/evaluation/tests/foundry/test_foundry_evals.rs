//! `tests/test_foundry_evals.py`: the results.

mod workflows;

use agent_framework_evaluation::{EvalResults, ResultCounts, RunStatus};

fn counted(passed: u64, failed: u64, errored: u64) -> EvalResults {
    let mut counts = ResultCounts::new(passed, failed);
    counts.errored = errored;
    let mut results = EvalResults::new("test").with_counts(counts);
    results.eval_id = "e".into();
    results.run_id = "r".into();
    results
}

mod test_eval_results {
    use super::*;

    #[test]
    fn test_all_passed_true() {
        let results = counted(3, 0, 0);
        assert!(results.all_passed());
        assert_eq!(
            (results.passed(), results.failed(), results.total()),
            (3, 0, 3)
        );
    }

    #[test]
    fn test_all_passed_false_on_failure() {
        let results = counted(2, 1, 0);
        assert!(!results.all_passed());
        assert_eq!(results.failed(), 1);
    }

    #[test]
    fn test_all_passed_false_on_error() {
        assert!(!counted(2, 0, 1).all_passed());
    }

    #[test]
    fn test_all_passed_false_on_non_completed() {
        let mut results = counted(2, 0, 0);
        results.status = RunStatus::TIMEOUT;
        assert!(!results.all_passed());
    }

    #[test]
    fn test_all_passed_false_on_empty() {
        assert!(!counted(0, 0, 0).all_passed());
    }

    #[test]
    fn test_raise_for_status_succeeds() {
        counted(1, 0, 0).ensure_passed().unwrap();
    }

    #[test]
    fn test_raise_for_status_raises() {
        let error = counted(1, 1, 0).ensure_passed().unwrap_err();
        assert!(error.message().contains("1 passed, 1 failed"), "{error}");
    }

    #[test]
    fn test_raise_for_status_custom_message() {
        let mut results = EvalResults::new("test");
        results.status = RunStatus::FAILED;
        let error = results.ensure_passed_or("custom error").unwrap_err();
        assert!(error.message().contains("custom error"));
    }

    #[test]
    fn test_none_result_counts() {
        let results = EvalResults::new("test");
        assert_eq!(
            (results.passed(), results.failed(), results.total()),
            (0, 0, 0)
        );
        assert!(!results.all_passed());
    }
}

mod test_eval_results_sub_results {
    use super::*;

    #[test]
    fn test_sub_results_default_empty() {
        let results = counted(1, 0, 0);
        assert!(results.sub_results.is_empty());
        assert!(results.all_passed());
    }

    #[test]
    fn test_all_passed_checks_sub_results() {
        let parent = counted(2, 0, 0)
            .with_sub_result("agent-a", counted(1, 0, 0))
            .with_sub_result("agent-b", counted(1, 1, 0));
        assert!(!parent.all_passed());
    }

    #[test]
    fn test_all_passed_with_all_sub_passing() {
        let parent = counted(2, 0, 0).with_sub_result("agent-a", counted(1, 0, 0));
        assert!(parent.all_passed());
    }

    #[test]
    fn test_raise_for_status_includes_failed_agents() {
        let parent = counted(2, 0, 0)
            .with_sub_result("good-agent", counted(1, 0, 0))
            .with_sub_result("bad-agent", counted(0, 1, 0));
        let error = parent.ensure_passed().unwrap_err();
        assert!(error.message().contains("Failed: bad-agent."), "{error}");
    }
}

mod test_eval_item_result {
    use agent_framework_evaluation::{EvalItemResult, EvalScoreResult};

    #[test]
    fn test_status_properties() {
        for (status, facts) in [
            ("pass", (true, false, false)),
            ("fail", (false, true, false)),
            ("error", (false, false, true)),
            ("errored", (false, false, true)),
        ] {
            let item = EvalItemResult::new("1", status);
            let found = (item.is_passed(), item.is_failed(), item.is_error());
            assert_eq!(found, facts, "{status}");
        }
    }

    #[test]
    fn test_with_scores() {
        let item = EvalItemResult::new("1", "fail").with_scores(vec![
            EvalScoreResult::new("relevance", 0.9).with_passed(true),
            EvalScoreResult::new("coherence", 0.3).with_passed(false),
        ]);
        let passed: Vec<_> = item.scores.iter().map(|score| score.passed).collect();
        assert_eq!(passed, [Some(true), Some(false)]);
    }

    #[test]
    fn test_with_error() {
        let mut item = EvalItemResult::new("1", "error");
        item.error_code = Some("QueryExtractionError".into());
        item.error_message = Some("Query list cannot be empty".into());
        assert!(item.is_error());
        assert_eq!(item.error_code.as_deref(), Some("QueryExtractionError"));
    }

    #[test]
    fn test_with_token_usage() {
        let mut item = EvalItemResult::new("1", "pass");
        let usage = [
            ("prompt_tokens", 100),
            ("completion_tokens", 50),
            ("total_tokens", 150),
        ];
        item.token_usage = usage.map(|(name, count)| (name.to_owned(), count)).into();
        assert_eq!(item.token_usage["total_tokens"], 150);
    }
}

mod test_eval_results_with_items {
    use agent_framework_evaluation::EvalItemResult;

    use super::*;

    #[test]
    fn test_item_status_properties() {
        let mut results = counted(2, 1, 1);
        results.items = ["pass", "pass", "fail", "error"]
            .map(|status| EvalItemResult::new("1", status))
            .into();
        let count =
            |is: fn(&EvalItemResult) -> bool| results.items.iter().filter(|item| is(item)).count();
        assert_eq!(count(EvalItemResult::is_passed), 2);
        assert_eq!(count(EvalItemResult::is_failed), 1);
        assert_eq!(count(EvalItemResult::is_error), 1);
    }

    #[test]
    fn test_raise_for_status_includes_errored_items() {
        let mut results = counted(0, 0, 2);
        for (id, code) in [("i1", "QueryExtractionError"), ("i2", "TimeoutError")] {
            let mut item = EvalItemResult::new(id, "error");
            item.error_code = Some(code.into());
            results.items.push(item);
        }
        let error = results.ensure_passed().unwrap_err();
        let expected = "Errored items: i1: QueryExtractionError, i2: TimeoutError.";
        assert!(error.message().contains(expected), "{error}");
    }
}
