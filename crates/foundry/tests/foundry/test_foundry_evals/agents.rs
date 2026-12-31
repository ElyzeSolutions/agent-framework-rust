//! Answers that a program has already.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, ChatResponse, Message};
use agent_framework_evaluation::{AgentEvaluation, EvalCase, EvalResults, RunStatus};
use agent_framework_foundry::FoundryEvals;
use agent_framework_foundry::evals::builtin;
use agent_framework_testkit::{FakeClient, tool};

use crate::evals::{Runs, completed};
use crate::requests::run;

fn answered(question: &str, answer: &str) -> EvalCase {
    let mut response = AgentResponse::default();
    response.messages.push(Message::assistant(answer));
    EvalCase::new(question).answered(response)
}

fn agent(name: &str) -> ChatAgent {
    let tool = tool(name, &[], |_| "ok".to_owned());
    let client = FakeClient::new([ChatResponse::default()]);
    ChatAgent::builder(client).tools(tool).build().unwrap()
}

fn evaluate(evaluation: AgentEvaluation<'_>, evals: FoundryEvals) -> EvalResults {
    let mut results = run(evaluation.evaluator(evals).run()).unwrap();
    assert_eq!(results.len(), 1);
    results.remove(0)
}

mod test_evaluate_agent_with_responses {
    use super::*;

    #[test]
    fn test_fallback_to_dataset_with_query() {
        let runs = Runs::good();
        let cases = [answered("What's the weather?", "It's sunny.")];
        let results = evaluate(AgentEvaluation::new(cases), runs.evals().build().unwrap());
        assert_eq!(results.status, RunStatus::COMPLETED);
        assert!(results.all_passed());
        assert_eq!(runs.source()["type"], "jsonl");
        assert_eq!(runs.rows().len(), 1);
        assert_eq!(runs.rows()[0]["query"], "What's the weather?");
        assert_eq!(runs.rows()[0]["response"], "It's sunny.");
    }

    #[test]
    fn test_fallback_with_agent_extracts_tools() {
        let runs = Runs::good();
        let agent = agent("my_tool");
        let evaluation = AgentEvaluation::new([answered("Do the thing", "Result.")]);
        let evals = runs.evals().build().unwrap();
        let results = evaluate(evaluation.agent(&agent), evals);
        assert_eq!(results.status, RunStatus::COMPLETED);
        assert_eq!(runs.rows()[0]["tool_definitions"][0]["name"], "my_tool");
    }

    #[test]
    fn test_fallback_multiple_responses_with_queries() {
        let runs = Runs::new([completed(2)], []);
        let cases = [
            answered("Question 1", "Answer 1"),
            answered("Question 2", "Answer 2"),
        ];
        let results = evaluate(AgentEvaluation::new(cases), runs.evals().build().unwrap());
        assert_eq!(results.passed(), 2);
        let rows = runs.rows();
        let questions: Vec<_> = rows.iter().map(|row| &row["query"]).collect();
        assert_eq!(questions, ["Question 1", "Question 2"]);
    }

    #[test]
    fn test_tool_evaluators_with_query_and_agent_uses_dataset_path() {
        let runs = Runs::good();
        let agent = agent("get_weather");
        let evaluation = AgentEvaluation::new([answered("What's the weather?", "It's sunny")]);
        let evals = runs.evals().evaluator(builtin::TOOL_CALL_ACCURACY);
        evaluate(evaluation.agent(&agent), evals.build().unwrap());
        assert_eq!(runs.source()["type"], "jsonl");
        assert_eq!(runs.names(0), ["builtin.tool_call_accuracy"]);
        assert!(runs.rows()[0]["tool_definitions"].is_array());
    }
}
