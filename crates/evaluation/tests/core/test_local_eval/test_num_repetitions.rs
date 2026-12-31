//! An agent that gets each question more than one time.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_evaluation::{
    AgentEvaluation, Case, Check, EvalCase, EvalItem, ExpectedToolCall, keyword_check,
    tool_calls_present,
};

use super::Fixed;

fn agent() -> Fixed {
    Fixed::new(vec![Message::assistant("reply")])
}

/// The expected output of each item, in the order of the items.
async fn seen(cases: Vec<EvalCase>, repetitions: u32) -> Vec<String> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    let check = Check::new("capture", move |item: &EvalItem| {
        let expected = item.expected_output.as_deref().unwrap_or_default();
        store.lock().unwrap().push(expected.to_owned());
        true
    });
    let evaluation = AgentEvaluation::new(cases)
        .repetitions(repetitions)
        .check(check);
    evaluation.agent(&agent()).run().await.unwrap();
    let seen = seen.lock().unwrap();
    seen.clone()
}

fn cases(names: &[&str]) -> Vec<EvalCase> {
    let case = |name: &&str| EvalCase::new("Q").expect_output(*name);
    names.iter().map(case).collect()
}

#[tokio::test]
async fn test_num_repetitions_validation_rejects_zero() {
    let evaluation = AgentEvaluation::new(["Hello"]).repetitions(0);
    let evaluation = evaluation.check(keyword_check(["hello"], Case::Ignore));
    let error = evaluation.run().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error.message().contains("repetitions must be >= 1"),
        "{error}"
    );
}

#[tokio::test]
async fn test_num_repetitions_multiplies_items() {
    let agent = agent();
    let evaluation = AgentEvaluation::new(["Q1", "Q2"]).agent(&agent);
    let results = evaluation
        .repetitions(2)
        .check(keyword_check(["reply"], Case::Ignore))
        .run()
        .await
        .unwrap();
    assert_eq!(results[0].total(), 4);
    assert_eq!(agent.runs(), 4);
}

#[tokio::test]
async fn test_num_repetitions_with_expected_output() {
    assert_eq!(seen(cases(&["A", "B"]), 2).await, ["A", "B", "A", "B"]);
}

#[tokio::test]
async fn test_num_repetitions_with_expected_tool_calls() {
    let call = Content::function_call("c1", "get_weather", r#"{"location": "NYC"}"#);
    let agent = Fixed::new(vec![
        Message::new(Role::ASSISTANT, vec![call]),
        Message::tool(vec![Content::function_result("c1", "Sunny")]),
        Message::assistant("It's sunny"),
    ]);
    let case = EvalCase::new("Q1").expect_tool_call(ExpectedToolCall::new("get_weather"));
    let evaluation = AgentEvaluation::new([case]).agent(&agent).repetitions(2);
    let results = evaluation.check(tool_calls_present()).run().await.unwrap();
    assert_eq!((results[0].total(), results[0].passed()), (2, 2));
}

/// The class `TestEvaluateAgentModuloWrapping`.
pub(super) async fn three_questions_two_times() -> Vec<String> {
    seen(cases(&["A", "B", "C"]), 2).await
}
