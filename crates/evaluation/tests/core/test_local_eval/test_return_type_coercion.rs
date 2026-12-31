//! What the code of a check can give back.

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_evaluation::{Check, CheckResult};
use serde_json::{Value, json};

use super::weather_item;

pub(super) async fn of(value: Value) -> Result<CheckResult> {
    let check = Check::new("test_check", move |_| value.clone());
    check.run(&weather_item()).await
}

pub(super) async fn error_of(value: Value) -> String {
    let error = of(value).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidType);
    assert!(error.message().contains("test_check"), "{error}");
    error.message().to_owned()
}

#[tokio::test]
async fn test_dict_with_score() {
    let result = of(json!({"score": 0.9, "reason": "good answer"}))
        .await
        .unwrap();
    assert!(result.passed);
    assert_eq!(result.reason, "good answer");
}

#[tokio::test]
async fn test_dict_with_score_below_threshold() {
    assert!(!of(json!({"score": 0.3})).await.unwrap().passed);
}

#[tokio::test]
async fn test_dict_with_custom_threshold() {
    let result = of(json!({"score": 0.3, "threshold": 0.2})).await.unwrap();
    assert!(result.passed);
}

#[tokio::test]
async fn test_dict_with_passed() {
    let result = of(json!({"passed": true, "reason": "all good"}))
        .await
        .unwrap();
    assert!(result.passed);
    assert_eq!(result.reason, "all good");
}

#[tokio::test]
async fn test_dict_with_passed_and_score_keeps_score() {
    let result = of(json!({"passed": true, "score": 0.3})).await.unwrap();
    assert!(result.passed);
    assert_eq!(result.score, Some(0.3));
}

#[tokio::test]
async fn test_dict_with_score_and_string_passed_raises() {
    let value = json!({"score": 0.1, "passed": "false", "reason": "judge said no"});
    let text = error_of(value).await;
    assert!(
        text.contains(r#"non-boolean 'passed' value: "false""#),
        "{text}"
    );
}

#[tokio::test]
async fn test_check_result_passthrough() {
    let check = Check::new("returns_check_result", |_| {
        CheckResult::new(true, "direct result").with_check_name("custom")
    });
    let result = check.run(&weather_item()).await.unwrap();
    assert!(result.passed);
    assert_eq!(result.reason, "direct result");
    assert_eq!(result.check_name.as_deref(), Some("custom"));
}

#[tokio::test]
async fn test_unsupported_return_type() {
    for value in [json!("oops"), json!(null), json!([1]), json!({"other": 1})] {
        assert!(error_of(value).await.contains("unsupported type"));
    }
}

#[tokio::test]
async fn test_int_return() {
    let check = Check::new("int_score", |_| 1);
    assert!(check.run(&weather_item()).await.unwrap().passed);
}
