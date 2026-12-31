//! `tests/core/test_local_eval.py`

mod test_assert_no_failed_items;
mod test_assert_score_at_least;
mod test_coerce_result_score_error;
mod test_num_repetitions;
mod test_per_item_results;
mod test_return_type_coercion;
mod test_rubric_assertions;
mod test_tier2_ground_truth;
mod test_tier3_full_context;
mod test_tool_call_args_match;
mod test_tool_calls_present;

use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::Tool;
use agent_framework_core::types::{AgentResponse, Arguments, Content, FunctionCall, Message, Role};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ResponseStream, RunRequest};
use agent_framework_evaluation::{
    Case, Check, CheckResult, EvalContext, EvalItem, EvalResults, Evaluator, Evaluators,
    ExpectedToolCall, LocalEvaluator, keyword_check,
};
use serde_json::json;

fn item_of(query: &str, response: &str) -> EvalItem {
    EvalItem::new(vec![Message::user(query), Message::assistant(response)])
}

fn weather_item() -> EvalItem {
    item_of("What's the weather in Paris?", "It's sunny and 75°F")
}

/// An item with these tool calls between the question and the last answer.
fn call_item(calls: Vec<(&str, Option<Arguments>)>, expected: Vec<ExpectedToolCall>) -> EvalItem {
    let mut messages = vec![Message::user("Do something")];
    for (name, arguments) in calls {
        let mut call = FunctionCall::new(format!("call_{name}"), name, "");
        call.arguments = arguments;
        messages.push(Message::new(Role::ASSISTANT, vec![call.into()]));
    }
    messages.push(Message::assistant("Done"));
    EvalItem::new(messages).with_expected_tool_calls(expected)
}

async fn run(check: Check, item: &EvalItem) -> CheckResult {
    check.run(item).await.unwrap()
}

async fn evaluate(checks: impl IntoIterator<Item = Check>, items: &[EvalItem]) -> EvalResults {
    let context = EvalContext::new("test");
    let local = LocalEvaluator::new(checks);
    local.evaluate(items, &context).await.unwrap()
}

/// Always gives the same answer.
struct Fixed {
    info: AgentInfo,
    answer: AgentResponse,
    runs: AtomicU32,
}

impl Fixed {
    fn new(answer: Vec<Message>) -> Self {
        let info = AgentInfo {
            name: Some("test".into()),
            ..AgentInfo::default()
        };
        Self {
            info,
            answer: AgentResponse::new(answer),
            runs: AtomicU32::new(0),
        }
    }

    fn runs(&self) -> u32 {
        self.runs.load(Ordering::Relaxed)
    }
}

impl Agent for Fixed {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, _request: RunRequest) -> AgentStream {
        self.runs.fetch_add(1, Ordering::Relaxed);
        let answer = self.answer.clone();
        ResponseStream::generate(async move |_| Ok(answer))
    }
}

mod test_tier1_simple_checks {
    use super::*;

    #[tokio::test]
    async fn test_bool_return_true() {
        let check = Check::new("has_temperature", |item| item.response().contains("°F"));
        let result = run(check, &weather_item()).await;
        assert!(result.passed);
        assert_eq!(result.check_name.as_deref(), Some("has_temperature"));
    }

    #[tokio::test]
    async fn test_bool_return_false() {
        let check = Check::new("has_celsius", |item| item.response().contains("°C"));
        assert!(!run(check, &weather_item()).await.passed);
    }

    #[tokio::test]
    async fn test_float_return_passing() {
        let check = Check::new("length_score", |item| {
            let length = u32::try_from(item.response().len()).unwrap();
            (f64::from(length) / 10.0).min(1.0)
        });
        let result = run(check, &weather_item()).await;
        assert!(result.passed);
        assert_eq!(result.reason, "score=1.000");
    }

    #[tokio::test]
    async fn test_float_return_failing() {
        let check = Check::new("always_low", |_| 0.1);
        assert!(!run(check, &weather_item()).await.passed);
    }

    #[tokio::test]
    async fn test_response_only() {
        let check = Check::new("is_short", |item| item.response().len() < 1000);
        assert!(run(check, &weather_item()).await.passed);
    }

    #[tokio::test]
    async fn test_query_only() {
        let check = Check::new("is_question", |item| item.query().contains('?'));
        assert!(run(check, &weather_item()).await.passed);
    }
}

mod test_decorator_variants {
    use super::*;

    fn has_answer(item: &EvalItem) -> bool {
        !item.response().is_empty()
    }

    #[tokio::test]
    async fn test_decorator_no_parens() {
        assert!(
            run(Check::new("my_check", |_| true), &weather_item())
                .await
                .passed
        );
    }

    #[tokio::test]
    async fn test_decorator_with_name() {
        let check = Check::new("custom_name", |_| true);
        assert_eq!(check.name(), "custom_name");
        let result = run(check, &weather_item()).await;
        assert_eq!(result.check_name.as_deref(), Some("custom_name"));
    }

    #[tokio::test]
    async fn test_direct_call() {
        let result = run(Check::new("direct", has_answer), &weather_item()).await;
        assert!(result.passed);
        assert_eq!(result.check_name.as_deref(), Some("direct"));
    }
}

mod test_error_handling {
    use super::*;

    #[tokio::test]
    async fn test_async_function_works_with_evaluator() {
        let check = Check::from_async("async_fn", async |_| true);
        assert!(run(check, &weather_item()).await.passed);
    }
}

mod test_local_evaluator_integration {
    use agent_framework_evaluation::{ResultCounts, RunStatus};

    use super::*;

    #[tokio::test]
    async fn test_zero_checks() {
        let results = evaluate([], &[weather_item()]).await;
        assert_eq!(results.counts, Some(ResultCounts::new(0, 1)));
        assert!(!results.all_passed());
        assert_eq!(results.items[0].scores, []);
        results.ensure_passed().unwrap_err();
    }

    #[tokio::test]
    async fn test_mixed_checks() {
        let length = Check::new("length_ok", |item| item.response().len() > 5);
        let checks = [keyword_check(["sunny"], Case::Ignore), length];
        let results = evaluate(checks, &[weather_item()]).await;
        assert_eq!(results.status, RunStatus::COMPLETED);
        assert_eq!(results.counts, Some(ResultCounts::new(1, 0)));
    }

    #[tokio::test]
    async fn test_evaluator_failure_counted() {
        let check = Check::new("always_fail", |_| false);
        assert_eq!(evaluate([check], &[weather_item()]).await.failed(), 1);
    }

    #[tokio::test]
    async fn test_multiple_evaluators() {
        let checks = [
            Check::new("check_a", |_| 0.9),
            Check::new("check_b", |_| true),
            Check::new("check_c", |_| json!({"score": 0.8, "reason": "looks good"})),
        ];
        let results = evaluate(checks, &[weather_item()]).await;
        assert_eq!(results.passed(), 1);
        let names: Vec<_> = results.per_evaluator.keys().collect();
        assert_eq!(names, ["check_a", "check_b", "check_c"]);
    }
}

mod test_async_function_evaluator {
    use super::*;

    #[tokio::test]
    async fn test_async_evaluator_in_local() {
        let check = Check::from_async("async_check", async |item: EvalItem| {
            !item.response().is_empty()
        });
        assert_eq!(evaluate([check], &[weather_item()]).await.passed(), 1);
    }

    #[tokio::test]
    async fn test_async_with_name() {
        let result = run(
            Check::from_async("named_async", async |_| 0.75),
            &weather_item(),
        )
        .await;
        assert!(result.passed);
        assert_eq!(result.check_name.as_deref(), Some("named_async"));
    }
}

mod test_auto_wrap_eval_checks {
    use super::*;

    async fn evaluate(evaluators: Evaluators) -> Vec<EvalResults> {
        let items = [item_of("Q", "It is sunny and warm today")];
        let context = EvalContext::new("test");
        evaluators.evaluate(&items, &context).await.unwrap()
    }

    #[tokio::test]
    async fn test_bare_check_in_evaluators_list() {
        let check = Check::new("is_long", |item| item.response().split(' ').count() > 2);
        let results = evaluate(Evaluators::default().check(check)).await;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].passed(), 1);
        assert_eq!(results[0].run_id, "test");
    }

    #[tokio::test]
    async fn test_mixed_evaluators_and_checks() {
        let local = LocalEvaluator::new([keyword_check(["sunny"], Case::Ignore)]);
        let evaluators = Evaluators::default()
            .evaluator(local)
            .check(Check::new("has_words", |item| !item.response().is_empty()));
        let results = evaluate(evaluators).await;
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|results| results.passed() == 1));
        assert_eq!(results[0].run_id, "test (Local)");
    }

    #[tokio::test]
    async fn test_adjacent_checks_grouped() {
        let evaluators = Evaluators::default()
            .check(Check::new("check_a", |_| true))
            .check(Check::new("check_b", |_| true));
        let results = evaluate(evaluators).await;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].passed(), 1);
        assert_eq!(results[0].per_evaluator.len(), 2);
    }
}

mod test_expected_tool_call_type {
    use super::*;

    #[test]
    fn test_name_only() {
        let call = ExpectedToolCall::new("get_weather");
        assert_eq!(call.name, "get_weather");
        assert_eq!(call.arguments, None);
    }

    #[test]
    fn test_name_and_args() {
        let arguments = json!({"location": "NYC"}).as_object().unwrap().clone();
        let call = ExpectedToolCall::new("get_weather").with_arguments(arguments.clone());
        assert_eq!(call.arguments, Some(arguments));
    }
}

mod test_expected_tool_calls_field_injection {
    use super::*;

    #[tokio::test]
    async fn test_injection() {
        let expected = ["a", "b"].map(ExpectedToolCall::new).into();
        let check = Check::new("check_tools", |item| item.expected_tool_calls.len() == 2);
        assert!(run(check, &call_item(vec![], expected)).await.passed);
    }

    #[tokio::test]
    async fn test_injection_empty_default() {
        let check = Check::new("check_tools", |item| item.expected_tool_calls.is_empty());
        assert!(run(check, &call_item(vec![], vec![])).await.passed);
    }
}

mod test_tool_called_check_mode_any {
    use agent_framework_evaluation::{ToolMatch, tool_called_check};

    use super::*;

    #[tokio::test]
    async fn test_any_mode_one_tool_called() {
        let item = EvalItem::new(vec![
            Message::user("Do something"),
            Message::new(
                Role::ASSISTANT,
                vec![Content::function_call("c1", "tool_a", "{}")],
            ),
            Message::tool(vec![Content::function_result("c1", "ok")]),
            Message::assistant("Done"),
        ]);
        let check = tool_called_check(["tool_a", "tool_b"], ToolMatch::Any);
        assert!(run(check, &item).await.passed);
    }

    #[tokio::test]
    async fn test_any_mode_none_called() {
        let item = item_of("Do something", "I can't use tools");
        let check = tool_called_check(["tool_a", "tool_b"], ToolMatch::Any);
        let result = run(check, &item).await;
        assert!(!result.passed);
        assert!(result.reason.contains("None of expected tools"));
    }
}

mod test_all_passed_sub_results {
    use agent_framework_evaluation::ResultCounts;

    use super::*;

    fn good() -> EvalResults {
        EvalResults::new("Local").with_counts(ResultCounts::new(2, 0))
    }

    #[test]
    fn test_all_passed_ignores_own_counts_when_none() {
        let parent = EvalResults::new("Local").with_sub_result("agent1", good());
        assert!(parent.all_passed());
    }

    #[test]
    fn test_all_passed_parent_fails_when_own_counts_fail() {
        let parent = EvalResults::new("Local")
            .with_counts(ResultCounts::new(1, 1))
            .with_sub_result("agent1", good());
        assert!(!parent.all_passed());
    }
}

mod test_bare_check_via_evaluate_agent {
    use agent_framework_evaluation::AgentEvaluation;

    use super::*;

    #[tokio::test]
    async fn test_bare_check_through_evaluate_agent() {
        let agent = Fixed::new(vec![Message::assistant("The weather is sunny")]);
        let results = AgentEvaluation::new(["Q"])
            .agent(&agent)
            .check(keyword_check(["weather"], Case::Ignore))
            .run()
            .await
            .unwrap();
        assert_eq!((results[0].total(), results[0].passed()), (1, 1));
        assert_eq!(results[0].run_id, "Eval: test");
    }
}

mod test_evaluate_agent_queries_without_agent {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_evaluation::AgentEvaluation;

    use super::*;

    #[tokio::test]
    async fn test_queries_without_agent_gives_clear_error() {
        let evaluation = AgentEvaluation::new(["hello"]).check(keyword_check(["x"], Case::Ignore));
        let error = evaluation.run().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("Provide an agent"), "{error}");
    }
}

mod test_evaluate_agent_modulo_wrapping {
    use super::*;

    #[tokio::test]
    async fn test_modulo_stamps_correct_expected_output() {
        let seen = test_num_repetitions::three_questions_two_times().await;
        assert_eq!(seen, ["A", "B", "C", "A", "B", "C"]);
    }
}
