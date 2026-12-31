//! `FoundryEvalsTests.cs`: whole runs, and the parts of a rubric.

use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_evaluation::{EvalContext, GeneratedEvaluatorRef, ResultCounts, RubricScore};
use agent_framework_foundry::evals::{EvaluatorSpec, TraceSelection};
use serde_json::{Value, json};

use crate::evals::{Runs, asked, completed, evaluate, item, results_of};
use crate::requests::{map, run};

#[test]
fn evaluate_async_partial_sample_fields_preserve_available_details_async() {
    let sample = json!({
        "error": {"message": "Incomplete sample"},
        "usage": {"total_tokens": 8},
        "input": [
            {"role": "system", "content": "Instructions"},
            {"role": "user", "content": null},
            {"role": "user", "content": "Hello"},
        ],
        "output": [{"role": "assistant", "content": null}, {"role": "assistant", "content": "Hi"}],
    });
    let unnamed = json!({"name": null, "passed": false});
    let results = results_of(json!([
        {"id": "item-1", "status": "failed", "results": [unnamed], "sample": sample},
        {"results": [{"passed": false}], "sample": {"error": {"code": "unavailable"}}},
        {"id": null, "status": null, "sample": {"error": {"code": "timeout"}}},
    ]));
    let [first, second, third] = results.items.as_slice() else {
        panic!("three items: {results:?}");
    };
    assert_eq!(first.error_code, None);
    assert_eq!(first.error_message.as_deref(), Some("Incomplete sample"));
    let usage: Vec<_> = first.token_usage.iter().collect();
    assert_eq!(usage, [(&"total_tokens".to_owned(), &8)]);
    assert_eq!(first.input_text.as_deref(), Some("Hello"));
    assert_eq!(first.output_text.as_deref(), Some("Hi"));
    assert_eq!((&*second.item_id, second.status.as_str()), ("", ""));
    assert_eq!(second.error_code.as_deref(), Some("unavailable"));
    assert_eq!(second.error_message, None);
    assert_eq!(second.token_usage.len(), 0);
    assert_eq!((&second.input_text, &second.output_text), (&None, &None));
    for item in [first, second] {
        assert_eq!(item.scores.len(), 1);
        assert_eq!(item.scores[0].name, "unknown");
        assert_eq!(item.scores[0].passed, Some(false));
    }
    assert_eq!((&*third.item_id, third.status.as_str()), ("", ""));
    assert_eq!(third.error_code.as_deref(), Some("timeout"));
    assert_eq!(third.scores.len(), 0);
}

/// .NET adds an empty item for a question without a result. In Rust the results have only what the service gave.
#[test]
fn evaluate_async_partial_paged_results_preserves_details_and_pads_missing_item_async() {
    for cursor in [Some("next-page"), None] {
        let part = json!({"id": "quality", "score": 5, "applicable": true, "weight": 2});
        let sample = json!({"properties": {"dimension_scores": [part]}});
        let mut first = json!({"has_more": true, "data": [{
            "id": "item-1",
            "status": "pass",
            "results": [
                {"name": "relevance", "score": 4.5, "passed": true, "sample": sample},
                {"name": "informational"},
            ],
            "sample": {
                "input": [{"role": "system", "content": "Be concise"}, {"role": "user", "content": "Hello"}],
                "output": [{"role": "assistant", "content": "Hi there"}],
                "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5},
            },
            "datasource_item": {"resp_id": "response-1"},
        }]});
        if let Some(cursor) = cursor {
            first["last_id"] = cursor.into();
        }
        let second = json!({"data": [{
            "id": "item-2",
            "status": "fail",
            "results": [{"name": "relevance", "passed": false}],
            "sample": {"error": {"code": "unavailable", "message": "No answer"}},
            "datasource_item": {"response_id": "response-2"},
        }]});
        let mut end = completed(1);
        end["per_testing_criteria_results"] =
            json!([{"testing_criteria": "relevance", "passed": 1, "failed": 0}]);
        let runs = Runs::new([end], [first, second]);
        let evals = runs.evals().evaluator("relevance").build().unwrap();
        let items = [
            asked("Hello", "Hi there")
                .with_context("Greeting")
                .with_expected_output("Hi"),
            asked("Question two", "Answer two"),
            asked("Question three", "Answer three"),
        ];
        let context = EvalContext::new("Quality");
        let results = run(agent_framework_evaluation::Evaluator::evaluate(
            &evals, &items, &context,
        ));
        let results = results.unwrap();

        let requests = runs.requests();
        assert_eq!(requests.len(), 5);
        assert!(!requests[3].path.contains("after="));
        let after = format!("?after={}", cursor.unwrap_or("item-1"));
        assert!(requests[4].path.ends_with(&after), "{}", requests[4].path);
        let start: Value = serde_json::from_slice(&requests[1].body).unwrap();
        assert_eq!(start["name"], "Quality Run");
        let schema = &runs.definition()["data_source_config"]["item_schema"]["properties"];
        assert!(schema["context"].is_object() && schema["ground_truth"].is_object());
        let rows = runs.rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            (&rows[0]["context"], &rows[0]["ground_truth"]),
            (&json!("Greeting"), &json!("Hi"))
        );
        assert_eq!(rows[1].get("ground_truth"), None);

        assert_eq!(results.per_evaluator["relevance"], ResultCounts::new(1, 0));
        assert_eq!(results.items.len(), 2);
        let first = &results.items[0];
        assert_eq!(first.response_id.as_deref(), Some("response-1"));
        assert_eq!(first.input_text.as_deref(), Some("Hello"));
        assert_eq!(first.output_text.as_deref(), Some("Hi there"));
        assert_eq!(first.token_usage["completion_tokens"], 2);
        let dimension = &first.scores[0].dimensions[0];
        assert_eq!(
            (&*dimension.id, dimension.score, dimension.weight),
            ("quality", Some(5), 2)
        );
        assert_eq!(
            (&*first.scores[1].name, first.scores[1].passed),
            ("informational", None)
        );
        let second = &results.items[1];
        assert_eq!(second.response_id.as_deref(), Some("response-2"));
        assert_eq!(second.error_message.as_deref(), Some("No answer"));
    }
}

/// .NET gives an error. In Rust and in Python the results say how the run ended, and `ensure_passed` makes the error.
#[test]
fn evaluate_async_unsuccessful_run_reports_status_and_skips_output_fetch_async() {
    let failed = json!({"status": "failed", "error": {"message": "No evaluator results"}});
    let cases = [
        (failed, "run_1 failed", "No evaluator results"),
        (json!({"status": "canceled"}), "run_1 canceled", ""),
    ];
    for (state, status, error) in cases {
        let runs = Runs::new([state], []);
        let results = evaluate(&runs.evals().build().unwrap(), &[item()]).unwrap();
        let text = results.ensure_passed().unwrap_err().to_string();
        assert!(text.contains(status) && text.contains(error), "{text}");
        assert_eq!(runs.requests().len(), 3);
    }
}

#[test]
fn evaluate_traces_async_with_response_or_trace_ids_sends_matching_data_source_async() {
    let selection = |responses: &[&str]| TraceSelection {
        response_ids: responses.iter().map(|&id| id.to_owned()).collect(),
        trace_ids: vec!["trace-1".to_owned()],
        agent_id: Some("agent-1".to_owned()),
        lookback_hours: 6,
    };
    let send = |selection: TraceSelection| {
        let runs = Runs::good();
        let evals = runs.evals().evaluator("coherence").build().unwrap();
        run(evals.evaluate_traces(&selection, &EvalContext::default())).unwrap();
        let definition = runs.definition();
        assert_eq!(definition["testing_criteria"][0]["name"], "coherence");
        assert_eq!(definition["testing_criteria"][0].get("data_mapping"), None);
        let scenario = definition["data_source_config"]["scenario"].clone();
        (scenario, runs.source())
    };
    let (scenario, source) = send(selection(&["response-1", "response-2"]));
    assert_eq!(scenario, "responses");
    let params = &source["item_generation_params"];
    assert_eq!(params["data_mapping"]["response_id"], "{{item.resp_id}}");
    assert_eq!(
        params["source"]["content"][1]["item"]["resp_id"],
        "response-2"
    );
    assert_eq!(source.get("trace_ids"), None);
    let (scenario, source) = send(selection(&[]));
    assert_eq!(scenario, "traces");
    let expected = json!({
        "type": "azure_ai_traces",
        "lookback_hours": 6,
        "agent_id": "agent-1",
        "trace_ids": ["trace-1"],
    });
    assert_eq!(source, expected);
}

#[test]
fn evaluate_foundry_target_async_polls_until_completed_and_sends_queries_in_order_async() {
    let runs = Runs::new([json!({"status": "in_progress"}), completed(1)], []);
    let evals = runs.evals().build().unwrap();
    let target = map(json!({"type": "azure_ai_agent", "name": "test-agent"}));
    let questions = ["Capital of France?", "Capital of Italy?"];
    let context = EvalContext::new("Geography");
    let results = run(evals.evaluate_target(&target, &questions, &context)).unwrap();
    assert_eq!(
        results.report_url.as_deref(),
        Some("https://ai.azure.com/run_1")
    );
    let requests = runs.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[2].path, requests[3].path);
    assert_eq!(runs.names(0).len(), 3);
    let start: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(start["name"], "Geography Run");
    assert_eq!(runs.source()["target"]["name"], "test-agent");
    assert_eq!(
        runs.rows(),
        questions.map(|question| json!({"query": question}))
    );
}

#[test]
fn evaluate_foundry_target_async_invalid_target_or_queries_fails_before_sending_async() {
    let runs = Runs::good();
    let evals = runs.evals().build().unwrap();
    let context = EvalContext::default();
    let agent = map(json!({"type": "azure_ai_agent"}));
    for (target, questions) in [(map(json!({})), &["Question"][..]), (agent, &[])] {
        let error = run(evals.evaluate_target(&target, questions, &context)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(runs.requests().len(), 0);
}

#[test]
fn constructor_non_positive_polling_options_throws() {
    let runs = Runs::good();
    assert!(runs.evals().poll_interval(Duration::ZERO).build().is_err());
    assert!(runs.evals().timeout(Duration::ZERO).build().is_err());
}

/// The parts of the score whose sample is this one.
fn parts(sample: Value) -> Vec<RubricScore> {
    let score = json!({"name": "my-rubric", "sample": sample});
    let mut results = results_of(json!([{"id": "oi_1", "status": "pass", "results": [score]}]));
    results.items.remove(0).scores.remove(0).dimensions
}

#[test]
fn parse_rubric_scores_unusable_nested_scores_falls_back_to_top_level_scores() {
    let found = parts(json!({
        "properties": {
            "dimension_scores": {"id": "not-an-array"},
            "rubric_scores": [{"id": false, "applicable": true, "weight": 1}],
        },
        "dimension_scores": [
            {"id": 17, "score": 3.75, "applicable": true, "weight": 2, "reason": "Good answer"},
            {"id": "", "score": 5, "applicable": true, "weight": 1},
        ],
    }));
    let expected = RubricScore {
        id: "17".to_owned(),
        score: Some(3),
        applicable: true,
        weight: 2,
        reason: "Good answer".to_owned(),
    };
    assert_eq!(found, [expected]);
}

#[test]
fn parse_rubric_scores_non_applicable_dimension_keeps_null_score_when_missing() {
    let part = json!({"id": "skipped", "applicable": false, "weight": 5, "reason": "n/a"});
    let found = parts(json!({"properties": {"dimension_scores": [part]}}));
    assert_eq!(found.len(), 1);
    assert_eq!(
        (&*found[0].id, found[0].applicable, found[0].score),
        ("skipped", false, None)
    );
}

#[test]
fn foundry_evaluator_spec_describes_evaluator_kind_and_version() {
    let builtin = EvaluatorSpec::from("relevance");
    let latest = EvaluatorSpec::from(GeneratedEvaluatorRef::latest("policy"));
    let pinned = EvaluatorSpec::from(GeneratedEvaluatorRef::new("policy", "3"));
    let labels = [&builtin, &latest, &pinned].map(ToString::to_string);
    assert_eq!(labels, ["relevance", "policy@latest", "policy@3"]);
    assert_ne!(latest, pinned);
    assert_eq!(pinned, GeneratedEvaluatorRef::new("policy", "3").into());
}
