//! Objects that say nothing clear about an item.

use serde_json::{Value, json};

use super::test_return_type_coercion::{error_of, of};

async fn is_refused(value: Value, text: &str) {
    let error = error_of(value).await;
    assert!(error.contains(text), "{error}");
}

#[tokio::test]
async fn test_non_numeric_score_raises() {
    is_refused(json!({"score": "high"}), "non-numeric 'score'").await;
}

#[tokio::test]
async fn test_none_score_raises() {
    is_refused(json!({"score": null}), "non-numeric 'score'").await;
}

#[tokio::test]
async fn test_non_boolean_passed_with_score_raises() {
    let value = json!({"score": 0.1, "passed": "false"});
    is_refused(value, r#"non-boolean 'passed' value: "false""#).await;
}

#[tokio::test]
async fn test_none_passed_with_score_raises() {
    let value = json!({"score": 0.8, "passed": null});
    is_refused(value, "non-boolean 'passed' value: null").await;
}

#[tokio::test]
async fn test_boolean_passed_with_score_respected() {
    for (score, passed) in [(0.9, false), (0.1, true)] {
        let result = of(json!({"score": score, "passed": passed})).await.unwrap();
        assert_eq!(result.passed, passed);
    }
}
