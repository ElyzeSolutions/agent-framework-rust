//! The checks that many programs need.

use agent_framework_core::types::{Content, JsonMap, Message, Role};
use agent_framework_evaluation::{
    Case, Check, CheckResult, EvalItem, ExpectedToolCall, ToolMatch, any_tool_called_check,
    contains_expected_check, has_image_check, keyword_check, non_empty_check, tool_call_args_match,
    tool_called_check,
};
use serde_json::{Value, json};

use super::weather_item;

async fn run(check: Check, item: &EvalItem) -> CheckResult {
    check.run(item).await.unwrap()
}

fn item(response: &str) -> EvalItem {
    EvalItem::new(vec![Message::user("q"), Message::assistant(response)])
}

fn map(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

/// An item with one call of `get_weather`.
fn call_item(arguments: &Value) -> EvalItem {
    let call = Content::function_call("c1", "get_weather", map(arguments));
    EvalItem::new(vec![
        Message::user("What is the weather?"),
        Message::new(Role::ASSISTANT, vec![call]),
        Message::tool(vec![Content::function_result("c1", "72°F and sunny")]),
        Message::assistant("The weather is sunny and 72°F."),
    ])
}

#[tokio::test]
async fn keyword_check_all_keywords_present_passes_async() {
    let check = keyword_check(["weather", "sunny"], Case::Ignore);
    assert!(run(check, &weather_item()).await.passed);
}

#[tokio::test]
async fn keyword_check_missing_keyword_fails_async() {
    let check = keyword_check(["weather", "snow"], Case::Ignore);
    let result = run(check, &weather_item()).await;
    assert!(!result.passed);
    assert_eq!(result.reason, r#"Missing keywords: ["snow"]"#);
}

#[tokio::test]
async fn keyword_check_case_insensitive_by_default_passes_async() {
    let check = keyword_check(["WEATHER", "SUNNY"], Case::default());
    assert!(run(check, &weather_item()).await.passed);
}

#[tokio::test]
async fn keyword_check_case_sensitive_fails_on_wrong_case_async() {
    let check = keyword_check(["WEATHER"], Case::Exact);
    assert!(!run(check, &weather_item()).await.passed);
}

#[tokio::test]
async fn tool_called_check_tool_present_passes_async() {
    let check = tool_called_check(["get_weather"], ToolMatch::All);
    assert!(
        run(check, &call_item(&json!({"city": "Seattle"})))
            .await
            .passed
    );
}

#[tokio::test]
async fn tool_called_check_tool_missing_fails_async() {
    let check = tool_called_check(["get_weather"], ToolMatch::All);
    let result = run(check, &weather_item()).await;
    assert!(!result.passed);
    assert!(result.reason.contains("get_weather"));
}

#[tokio::test]
async fn non_empty_passes_for_non_empty_response() {
    assert!(run(non_empty_check(1), &item("world")).await.passed);
}

#[tokio::test]
async fn non_empty_fails_for_empty_response() {
    assert!(!run(non_empty_check(1), &item("")).await.passed);
}

#[tokio::test]
async fn non_empty_fails_for_whitespace_response() {
    assert!(!run(non_empty_check(1), &item("   ")).await.passed);
}

#[tokio::test]
async fn contains_expected_passes_when_response_contains_expected() {
    let item = item("The answer is 4.").with_expected_output("4");
    assert!(
        run(contains_expected_check(Case::Ignore), &item)
            .await
            .passed
    );
}

#[tokio::test]
async fn contains_expected_fails_when_response_misses_expected() {
    let item = item("I don't know.").with_expected_output("4");
    assert!(
        !run(contains_expected_check(Case::Ignore), &item)
            .await
            .passed
    );
}

#[tokio::test]
async fn contains_expected_fails_when_no_expected_output() {
    let result = run(contains_expected_check(Case::Ignore), &item("world")).await;
    assert!(!result.passed);
    assert!(result.reason.contains("not set"));
}

#[tokio::test]
async fn contains_expected_case_sensitive_fails_on_case_mismatch() {
    let item = item("HELLO").with_expected_output("hello");
    assert!(
        !run(contains_expected_check(Case::Exact), &item)
            .await
            .passed
    );
}

#[tokio::test]
async fn contains_expected_case_insensitive_passes_on_case_mismatch() {
    let item = item("HELLO").with_expected_output("hello");
    assert!(
        run(contains_expected_check(Case::Ignore), &item)
            .await
            .passed
    );
}

#[tokio::test]
async fn has_image_content_passes_when_conversation_contains_image() {
    let image = Content::uri("https://example.com/img.png", Some("image/png")).unwrap();
    let question = Message::new(Role::USER, vec![Content::text("Describe this"), image]);
    let item = EvalItem::new(vec![question, Message::assistant("It's an image.")]);
    assert!(run(has_image_check(), &item).await.passed);
}

#[tokio::test]
async fn has_image_content_fails_when_no_image_in_conversation() {
    assert!(!run(has_image_check(), &item("world")).await.passed);
}

#[tokio::test]
async fn tool_calls_present_passes_when_conversation_has_tool_calls() {
    let item = call_item(&json!({"location": "Seattle"}));
    assert!(run(any_tool_called_check(), &item).await.passed);
}

#[tokio::test]
async fn tool_calls_present_fails_when_no_tool_calls() {
    assert!(!run(any_tool_called_check(), &item("world")).await.passed);
}

#[tokio::test]
async fn tool_call_args_match_matches_typed_expectations_against_json_arguments() {
    let mut arguments = json!({
        "city": "Seattle", "scale": 1.5, "days": 3.0,
        "includeWind": true, "includeRain": false, "hours": [9, 12.0],
    });
    let item = call_item(&arguments);
    arguments["days"] = json!(3);
    arguments["hours"] = json!([9, 12]);
    let expect = |arguments: &Value| {
        let call = ExpectedToolCall::new("get_weather").with_arguments(map(arguments));
        item.clone().with_expected_tool_calls([call])
    };
    let result = run(tool_call_args_match(), &expect(&arguments)).await;
    assert!(result.passed, "{}", result.reason);
    for (name, other) in [("includeRain", json!(true)), ("includeWind", json!(1))] {
        let mut wrong = arguments.clone();
        wrong[name] = other;
        let result = run(tool_call_args_match(), &expect(&wrong)).await;
        assert!(!result.passed);
        assert!(result.reason.contains("get_weather: args mismatch"));
    }
}
