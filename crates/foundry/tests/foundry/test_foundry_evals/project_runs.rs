//! Runs with data that the project finds itself.

use agent_framework_core::types::ErrorKind;
use agent_framework_evaluation::{EvalContext, RunStatus};
use agent_framework_foundry::evals::TraceSelection;
use serde_json::{Value, json};

use crate::evals::{Runs, completed};
use crate::requests::{map, run};

fn traces(runs: &Runs, selection: &TraceSelection) -> agent_framework_evaluation::EvalResults {
    let evals = runs.evals().build().unwrap();
    run(evals.evaluate_traces(selection, &EvalContext::default())).unwrap()
}

mod test_evaluate_traces {
    use super::*;

    #[test]
    fn test_raises_without_required_args() {
        let runs = Runs::good();
        let evals = runs.evals().build().unwrap();
        let nothing = TraceSelection::default();
        let error = run(evals.evaluate_traces(&nothing, &EvalContext::default())).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("Provide at least one of"));
        assert_eq!(runs.requests().len(), 0);
    }

    #[test]
    fn test_response_ids_path() {
        let score = json!({"name": "relevance", "score": 4});
        let item = json!({"id": "oi_resp", "status": "pass", "results": [score]});
        let runs = Runs::new([completed(1)], [json!({"data": [item]})]);
        let selection = TraceSelection {
            response_ids: vec!["resp_abc".to_owned(), "resp_def".to_owned()],
            ..TraceSelection::default()
        };
        let results = traces(&runs, &selection);
        assert_eq!(results.status, RunStatus::COMPLETED);
        assert_eq!(results.eval_id, "eval_1");
        assert_eq!(results.items.len(), 1);
        assert_eq!(results.items[0].item_id, "oi_resp");
        let source = runs.source();
        assert_eq!(source["type"], "azure_ai_responses");
        let rows = json!([{"item": {"resp_id": "resp_abc"}}, {"item": {"resp_id": "resp_def"}}]);
        assert_eq!(source["item_generation_params"]["source"]["content"], rows);
        let config = json!({"type": "azure_ai_source", "scenario": "responses"});
        assert_eq!(runs.definition()["data_source_config"], config);
    }

    #[test]
    fn test_trace_ids_path() {
        let runs = Runs::good();
        let selection = TraceSelection {
            trace_ids: vec!["trace_1".to_owned()],
            ..TraceSelection::default()
        };
        assert_eq!(traces(&runs, &selection).status, RunStatus::COMPLETED);
        assert_eq!(runs.source()["type"], "azure_ai_traces");
        assert_eq!(runs.source()["trace_ids"], json!(["trace_1"]));
    }
}

mod test_evaluate_traces_agent_id {
    use super::*;

    #[test]
    fn test_agent_id_only_path() {
        let runs = Runs::good();
        let selection = TraceSelection {
            agent_id: Some("my-agent".to_owned()),
            ..TraceSelection::default()
        };
        assert_eq!(traces(&runs, &selection).status, RunStatus::COMPLETED);
        let expected =
            json!({"type": "azure_ai_traces", "agent_id": "my-agent", "lookback_hours": 24});
        assert_eq!(runs.source(), expected);
    }
}

fn target(
    runs: &Runs,
    target: Value,
) -> agent_framework_core::types::Result<agent_framework_evaluation::EvalResults> {
    let evals = runs.evals().build().unwrap();
    let queries = ["Query 1", "Query 2"];
    run(evals.evaluate_target(&map(target), &queries, &EvalContext::default()))
}

mod test_evaluate_foundry_target {
    use super::*;

    #[test]
    fn test_happy_path() {
        let runs = Runs::new([completed(2)], []);
        let agent = json!({"type": "azure_ai_agent", "name": "my-agent"});
        let results = target(&runs, agent.clone()).unwrap();
        assert_eq!(results.eval_id, "eval_1");
        assert!(results.all_passed());
        let source = runs.source();
        assert_eq!(source["type"], "azure_ai_target_completions");
        assert_eq!(source["target"], agent);
        assert_eq!(
            runs.rows(),
            [json!({"query": "Query 1"}), json!({"query": "Query 2"})]
        );
        let scenario = &runs.definition()["data_source_config"]["scenario"];
        assert_eq!(scenario, "target_completions");
    }
}

mod test_evaluate_foundry_target_validation {
    use super::*;

    #[test]
    fn test_target_without_type_raises() {
        let runs = Runs::good();
        let error = target(&runs, json!({"name": "my-agent"})).unwrap_err();
        assert!(error.message().contains("'type' key"));
        assert_eq!(runs.requests().len(), 0);
    }
}
