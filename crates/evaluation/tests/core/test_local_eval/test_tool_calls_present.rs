//! Expected tools by their names.

use agent_framework_evaluation::{CheckResult, ExpectedToolCall, tool_calls_present};

use super::{call_item, run};

async fn check(called: &[&str], expected: &[&str]) -> CheckResult {
    let calls = called.iter().map(|name| (*name, None)).collect();
    let expected = expected
        .iter()
        .copied()
        .map(ExpectedToolCall::new)
        .collect();
    run(tool_calls_present(), &call_item(calls, expected)).await
}

#[tokio::test]
async fn test_all_present() {
    let result = check(&["get_weather", "get_news"], &["get_weather", "get_news"]).await;
    assert!(result.passed);
    assert_eq!(result.check_name.as_deref(), Some("tool_calls_present"));
}

#[tokio::test]
async fn test_missing_tool() {
    let result = check(&["get_weather"], &["get_weather", "get_news"]).await;
    assert!(!result.passed);
    assert!(result.reason.contains("get_news"));
}

#[tokio::test]
async fn test_extras_ok() {
    let result = check(&["get_weather", "get_news", "get_stock"], &["get_weather"]).await;
    assert!(result.passed);
}

#[tokio::test]
async fn test_no_expected() {
    let result = check(&["get_weather"], &[]).await;
    assert!(result.passed);
    assert!(result.reason.contains("No expected"));
}
