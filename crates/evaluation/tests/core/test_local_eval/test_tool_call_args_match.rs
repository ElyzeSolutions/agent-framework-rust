//! Expected tools with their arguments.

use agent_framework_core::types::{Arguments, Content, JsonMap};
use agent_framework_evaluation::{CheckResult, ExpectedToolCall, tool_call_args_match};
use serde_json::{Value, json};

use super::{call_item, run};

fn map(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

fn given(value: &Value) -> Arguments {
    map(value).into()
}

fn expected(name: &str, arguments: &Value) -> ExpectedToolCall {
    ExpectedToolCall::new(name).with_arguments(map(arguments))
}

async fn check(
    calls: Vec<(&str, Option<Arguments>)>,
    expected: Vec<ExpectedToolCall>,
) -> CheckResult {
    run(tool_call_args_match(), &call_item(calls, expected)).await
}

/// One call with these arguments, and nobody expects an argument.
async fn check_empty(arguments: Option<Arguments>) -> CheckResult {
    let expected = expected("get_weather", &json!({}));
    check(vec![("get_weather", arguments)], vec![expected]).await
}

fn is_mismatch(result: &CheckResult) -> bool {
    !result.passed && result.reason.contains("args mismatch")
}

#[tokio::test]
async fn test_name_only_match() {
    let calls = vec![("get_weather", Some(given(&json!({"location": "NYC"}))))];
    let result = check(calls, vec![ExpectedToolCall::new("get_weather")]).await;
    assert!(result.passed);
}

#[tokio::test]
async fn test_args_exact_match() {
    let arguments = Some(given(&json!({"location": "NYC", "units": "fahrenheit"})));
    let expected = expected("get_weather", &json!({"location": "NYC"}));
    assert!(
        check(vec![("get_weather", arguments)], vec![expected])
            .await
            .passed
    );
}

#[tokio::test]
async fn test_args_mismatch() {
    let arguments = Some(given(&json!({"location": "LA"})));
    let expected = expected("get_weather", &json!({"location": "NYC"}));
    assert!(is_mismatch(
        &check(vec![("get_weather", arguments)], vec![expected]).await
    ));
}

#[tokio::test]
async fn test_null_argument_requires_key() {
    for (arguments, passes) in [
        (json!({"location": "NYC"}), false),
        (json!({"location": "NYC", "units": null}), true),
        (json!({"location": "NYC", "units": "fahrenheit"}), false),
        (json!({"location": "NYC", "units": null, "days": 1}), true),
    ] {
        for form in [given(&arguments), arguments.to_string().into()] {
            let wanted = expected("get_weather", &json!({"location": "NYC", "units": null}));
            let result = check(vec![("get_weather", Some(form))], vec![wanted]).await;
            assert_eq!(result.passed, passes, "{arguments}");
        }
    }
}

#[tokio::test]
async fn test_empty_expected_args_matches_none_actual_args() {
    assert!(check_empty(None).await.passed);
}

#[tokio::test]
async fn test_empty_expected_args_matches_empty_actual_args() {
    assert!(check_empty(Some(given(&json!({})))).await.passed);
}

#[tokio::test]
async fn test_empty_expected_args_matches_empty_string_actual_args() {
    assert!(check_empty(Some("".into())).await.passed);
}

#[tokio::test]
async fn test_empty_expected_args_does_not_match_invalid_json() {
    assert!(is_mismatch(&check_empty(Some("not-json".into())).await));
}

#[tokio::test]
async fn test_empty_expected_args_does_not_match_non_object_json() {
    assert!(is_mismatch(&check_empty(Some("[]".into())).await));
}

/// The type of the arguments has no list, so such a call cannot come into a conversation: saved JSON with a list is refused.
#[test]
fn test_empty_expected_args_does_not_match_non_object_payload() {
    let saved = json!({"type": "function_call", "call_id": "c", "name": "f", "arguments": []});
    let error = serde_json::from_value::<Content>(saved).unwrap_err();
    assert!(error.to_string().contains("'arguments'"), "{error}");
}

#[tokio::test]
async fn test_tool_not_called() {
    let expected = expected("get_weather", &json!({"location": "NYC"}));
    let result = check(vec![("get_news", None)], vec![expected]).await;
    assert!(!result.passed);
    assert!(result.reason.contains("not called"));
}

#[tokio::test]
async fn test_multiple_expected() {
    let flight = json!({"destination": "LA", "date": "tomorrow"});
    let calls = vec![
        ("get_weather", Some(given(&json!({"location": "NYC"})))),
        ("book_flight", Some(given(&flight))),
    ];
    let expected = vec![
        expected("get_weather", &json!({"location": "NYC"})),
        expected("book_flight", &json!({"destination": "LA"})),
    ];
    assert!(check(calls, expected).await.passed);
}

#[tokio::test]
async fn test_no_expected() {
    assert!(check(vec![("get_weather", None)], vec![]).await.passed);
}
