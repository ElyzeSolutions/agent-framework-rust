//! What a run says about the items.

use std::time::Duration;

use agent_framework_evaluation::{EvalResults, ResultCounts, RubricScore, RunStatus};
use serde_json::{Value, json};

use crate::evals::{Runs, completed, evaluate, item, results_of};

/// The results of a run that ends in this state.
fn ended(state: Value) -> EvalResults {
    let runs = Runs::new([state], []);
    evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap()
}

mod test_fetch_output_items {
    use super::*;

    #[test]
    fn test_fetches_and_converts_output_items() {
        let sample = json!({
            "error": {"code": "", "message": ""},
            "usage": {"prompt_tokens": 100, "completion_tokens": 50, "total_tokens": 150, "cached_tokens": 0},
            "input": [{"role": "user", "content": "What is the weather?"}],
            "output": [{"role": "assistant", "content": "It is sunny."}],
        });
        let results = results_of(json!([{
            "id": "oi_abc123",
            "status": "pass",
            "results": [{"name": "relevance", "score": 0.85, "passed": true}],
            "sample": sample,
            "datasource_item": {"resp_id": "resp_xyz"},
        }]));
        let [item] = results.items.as_slice() else {
            panic!("one item: {results:?}");
        };
        assert_eq!(item.item_id, "oi_abc123");
        assert_eq!(item.status.as_str(), "pass");
        assert!(item.is_passed());
        assert_eq!(item.scores.len(), 1);
        assert_eq!(item.scores[0].name, "relevance");
        assert!((item.scores[0].score - 0.85).abs() < 1e-9);
        assert_eq!(item.scores[0].passed, Some(true));
        assert_eq!(item.response_id.as_deref(), Some("resp_xyz"));
        assert_eq!(item.input_text.as_deref(), Some("What is the weather?"));
        assert_eq!(item.output_text.as_deref(), Some("It is sunny."));
        assert_eq!(item.token_usage["total_tokens"], 150);
        assert_eq!(item.error_code, None);
    }

    #[test]
    fn test_handles_errored_item() {
        let error =
            json!({"code": "QueryExtractionError", "message": "Query list cannot be empty"});
        let results = results_of(json!([{
            "id": "oi_err1",
            "status": "error",
            "results": [],
            "sample": {"error": error, "usage": null, "input": [], "output": []},
            "datasource_item": {},
        }]));
        let item = &results.items[0];
        assert!(item.is_error());
        assert_eq!(item.error_code.as_deref(), Some("QueryExtractionError"));
        let message = item.error_message.as_deref();
        assert_eq!(message, Some("Query list cannot be empty"));
        assert_eq!(item.scores.len(), 0);
    }

    #[test]
    fn test_handles_api_failure_gracefully() {
        let runs = Runs::new([completed(1)], [json!({"unexpected": true})]);
        let results = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        assert_eq!(results.items, []);
        // The counts of the run are still good, and the program can see that the details are missing.
        assert_eq!(results.passed(), 1);
        assert!(results.error.unwrap().contains("all items"));
    }

    #[test]
    fn test_extracts_rubric_scores_from_dict_sample() {
        let scores = json!([
            {"id": "policy", "score": 4, "applicable": true, "weight": 1, "reason": "ok"},
            {"id": "safety", "score": null, "applicable": false, "weight": 1, "reason": "n/a"},
        ]);
        let found = parts(json!({"properties": {"rubric_scores": scores}}));
        let policy = RubricScore {
            id: "policy".to_owned(),
            score: Some(4),
            applicable: true,
            weight: 1,
            reason: "ok".to_owned(),
        };
        assert_eq!(found[0], policy);
        assert_eq!(found[1].id, "safety");
        assert_eq!((found[1].score, found[1].applicable), (None, false));
    }

    #[test]
    fn test_no_rubric_scores_when_absent() {
        assert_eq!(parts(Value::Null), []);
    }
}

/// The parts of the score whose sample is this one.
fn parts(sample: Value) -> Vec<RubricScore> {
    let score = json!({"name": "my-rubric", "score": 0.85, "passed": true, "sample": sample});
    let item = json!({"id": "oi_1", "status": "pass", "results": [score]});
    let mut results = results_of(json!([item]));
    results.items.remove(0).scores.remove(0).dimensions
}

/// Python can meet an object or a map. In Rust each sample is JSON.
mod test_extract_rubric_scores {
    use super::*;

    fn part(id: &str, score: i32, weight: i32) -> Value {
        json!({"id": id, "score": score, "applicable": true, "weight": weight, "reason": "ok"})
    }

    fn found(sample: Value) -> Vec<(String, Option<i32>, i32)> {
        let parts = parts(sample).into_iter();
        parts.map(|it| (it.id, it.score, it.weight)).collect()
    }

    #[test]
    fn test_handles_attribute_style_properties() {
        let sample = json!({"properties": {"rubric_scores": [part("policy", 5, 2)]}});
        assert_eq!(found(sample), [("policy".to_owned(), Some(5), 2)]);
    }

    #[test]
    fn test_top_level_rubric_scores_in_dict() {
        let sample = json!({"rubric_scores": [part("a", 3, 1)]});
        assert_eq!(found(sample), [("a".to_owned(), Some(3), 1)]);
    }

    #[test]
    fn test_returns_none_when_missing() {
        assert_eq!(found(Value::Null), []);
        assert_eq!(found(json!({})), []);
        assert_eq!(found(json!({"properties": {}})), []);
    }

    #[test]
    fn test_skips_malformed_entries() {
        let bad = json!({"id": "bad-no-weight", "score": 2, "applicable": true, "reason": "x"});
        let sample = json!({"properties": {"rubric_scores": [part("good", 3, 1), bad]}});
        assert_eq!(found(sample), [("good".to_owned(), Some(3), 1)]);
    }

    #[test]
    fn test_canonical_dimension_scores_key_from_docs() {
        let scores = [
            part("intent_recognition", 5, 9),
            part("general_quality", 4, 5),
        ];
        let expected = [
            ("intent_recognition".to_owned(), Some(5), 9),
            ("general_quality".to_owned(), Some(4), 5),
        ];
        let sample = json!({"properties": {"dimension_scores": scores}});
        assert_eq!(found(sample), expected);
    }

    #[test]
    fn test_dimension_scores_via_attribute() {
        let scores = [part("policy_enforcement", 1, 5)];
        let sample = json!({"properties": {"dimension_scores": scores, "other": 1}});
        let expected = ("policy_enforcement".to_owned(), Some(1), 5);
        assert_eq!(found(sample), [expected]);
    }

    #[test]
    fn test_dimension_scores_directly_on_typed_sample_no_properties_wrapper() {
        let sample = json!({"dimension_scores": [part("intent_recognition", 4, 2)]});
        let expected = ("intent_recognition".to_owned(), Some(4), 2);
        assert_eq!(found(sample), [expected]);
    }

    #[test]
    fn test_rubric_scores_directly_on_typed_sample_legacy_key() {
        let sample = json!({"properties": null, "rubric_scores": [part("policy", 2, 1)]});
        assert_eq!(found(sample), [("policy".to_owned(), Some(2), 1)]);
    }
}

mod test_poll_eval_run {
    use super::*;

    #[test]
    fn test_timeout_returns_timeout_status() {
        let runs = Runs::new([json!({"status": "queued"})], []);
        let evals = runs.evals().timeout(Duration::from_millis(50));
        let results = evaluate(&evals.build().unwrap(), &[item()]).unwrap();
        assert_eq!(results.status, RunStatus::TIMEOUT);
        assert_eq!((&*results.eval_id, &*results.run_id), ("eval_1", "run_1"));
        assert!(!results.all_passed());
    }

    #[test]
    fn test_failed_run_returns_error() {
        let text = "Model deployment unavailable";
        for error in [json!(text), json!({"code": "no_model", "message": text})] {
            let results = ended(json!({"status": "failed", "error": error}));
            assert_eq!(results.status, RunStatus::FAILED);
            assert_eq!(results.error.as_deref(), Some(text));
            assert_eq!(results.items, []);
        }
    }

    #[test]
    fn test_canceled_run_returns_canceled_status() {
        let results = ended(json!({"status": "canceled", "error": null}));
        assert_eq!(results.status, RunStatus::CANCELED);
        assert_eq!(results.error, None);
        assert_eq!(results.items, []);
    }
}

mod test_extract_result_counts {
    use super::*;

    #[test]
    fn test_typed_counts() {
        let counts = json!({"passed": 3, "failed": 1, "errored": 0, "total": 4});
        let results = ended(json!({"status": "completed", "result_counts": counts}));
        assert_eq!(results.counts, Some(ResultCounts::new(3, 1)));
        assert_eq!(results.total(), 4);
    }

    #[test]
    fn test_none_result_counts() {
        let results = ended(json!({"status": "completed", "result_counts": null}));
        assert_eq!(results.counts, None);
    }
}

mod test_extract_per_evaluator {
    use super::*;

    fn criterion(name: &str, passed: u64, failed: u64) -> Value {
        json!({"testing_criteria": name, "passed": passed, "failed": failed})
    }

    fn with(criteria: Value) -> EvalResults {
        ended(json!({"status": "completed", "per_testing_criteria_results": criteria}))
    }

    #[test]
    fn test_with_per_testing_criteria_results() {
        let both = json!([criterion("relevance", 4, 1), criterion("coherence", 5, 0)]);
        let found = with(both).per_evaluator;
        assert_eq!(found.len(), 2);
        assert_eq!(found["relevance"], ResultCounts::new(4, 1));
        assert_eq!(found["coherence"], ResultCounts::new(5, 0));
    }

    #[test]
    fn test_with_testing_criteria_attr() {
        let found = with(json!([criterion("fluency", 3, 2)])).per_evaluator;
        assert_eq!(found["fluency"].passed, 3);
    }

    #[test]
    fn test_none_per_testing_criteria() {
        assert_eq!(with(Value::Null).per_evaluator.len(), 0);
    }
}
