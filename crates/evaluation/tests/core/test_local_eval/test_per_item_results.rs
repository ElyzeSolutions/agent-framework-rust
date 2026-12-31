//! The results of single items.

use agent_framework_evaluation::{Check, Gate, ItemStatus};
use serde_json::json;

use super::{evaluate, item_of, weather_item};

#[tokio::test]
async fn test_items_populated_with_query_and_response() {
    let check = Check::new("is_sunny", |item| item.response().contains("sunny"));
    let results = evaluate([check], &[item_of("Weather?", "It's sunny!")]).await;
    assert_eq!(results.items.len(), 1);
    let item = &results.items[0];
    assert_eq!(item.item_id, "0");
    assert_eq!(item.status, ItemStatus::PASS);
    assert_eq!(item.input_text.as_deref(), Some("Weather?"));
    assert_eq!(item.output_text.as_deref(), Some("It's sunny!"));
    assert_eq!(item.scores.len(), 1);
    assert_eq!(item.scores[0].name, "is_sunny");
    assert_eq!(item.scores[0].passed, Some(true));
}

#[tokio::test]
async fn test_items_populated_on_failure() {
    let check = Check::new("always_fail", |_| false);
    let results = evaluate([check], &[item_of("Hello", "World")]).await;
    let item = &results.items[0];
    assert_eq!(item.status, ItemStatus::FAIL);
    assert_eq!(item.input_text.as_deref(), Some("Hello"));
    assert_eq!(item.output_text.as_deref(), Some("World"));
    assert_eq!(item.scores[0].passed, Some(false));
    assert!(item.scores[0].score.abs() < f64::EPSILON);
    assert_eq!(results.error.as_deref(), Some("always_fail: failed"));
}

#[tokio::test]
async fn test_multiple_items_indexed() {
    let items = [item_of("Q1", "R1"), item_of("Q2", "R2")];
    let results = evaluate([Check::new("pass_all", |_| true)], &items).await;
    let facts: Vec<_> = results
        .items
        .iter()
        .map(|it| {
            (
                &*it.item_id,
                it.input_text.as_deref(),
                it.output_text.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        facts,
        [("0", Some("Q1"), Some("R1")), ("1", Some("Q2"), Some("R2"))]
    );
}

#[tokio::test]
async fn test_numeric_evaluator_scores_are_preserved() {
    let checks = [
        Check::new("float_judge", |_| 0.6),
        Check::new("dict_judge", |_| json!({"score": 0.3, "threshold": 0.2})),
        Check::new("bool_check", |_| true),
    ];
    let results = evaluate(checks, &[weather_item()]).await;
    let scores = results.items[0].scores.iter();
    let scores: Vec<_> = scores.map(|it| (&*it.name, it.score, it.passed)).collect();
    let expected = [
        ("float_judge", 0.6),
        ("dict_judge", 0.3),
        ("bool_check", 1.0),
    ];
    assert_eq!(
        scores,
        expected.map(|(name, score)| (name, score, Some(true)))
    );
}

#[tokio::test]
async fn test_numeric_evaluator_score_below_gate_raises() {
    let results = evaluate([Check::new("judge", |_| 0.6)], &[weather_item()]).await;
    results.ensure(&Gate::score(0.5)).unwrap();
    let error = results.ensure(&Gate::score(0.8)).unwrap_err();
    assert!(error.message().contains("judge=0.600"), "{error}");
}
