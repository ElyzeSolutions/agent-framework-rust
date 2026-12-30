//! Token counts.

use agent_framework_types::{ChatResponse, ChatResponseUpdate, Content, MergeMode, UsageDetails};
use serde_json::{Value, json};

use super::{add, raw_texts, replacing, with_raw};

/// Counts as a provider or a saved file gives them. JSON can hold values that are not counts.
fn read(json: Value) -> UsageDetails {
    serde_json::from_value(json).unwrap()
}

fn sum(first: &UsageDetails, later: &UsageDetails) -> UsageDetails {
    let mut total = first.clone();
    total += later;
    total
}

fn input(count: i64) -> UsageDetails {
    UsageDetails::new().with(UsageDetails::INPUT, count)
}

#[test]
fn test_usage_details() {
    let usage = input(5)
        .with(UsageDetails::OUTPUT, 10)
        .with(UsageDetails::TOTAL, 15);
    assert_eq!(usage.get("input_token_count"), Some(5));
    assert_eq!(usage.get("output_token_count"), Some(10));
    assert_eq!(usage.get("total_token_count"), Some(15));
}

#[test]
fn test_usage_details_addition() {
    let first = input(5)
        .with(UsageDetails::OUTPUT, 10)
        .with(UsageDetails::TOTAL, 15)
        .with("test1", 10)
        .with("test2", 20);
    let later = input(3)
        .with(UsageDetails::OUTPUT, 6)
        .with(UsageDetails::TOTAL, 9)
        .with("test1", 10)
        .with("test3", 30);
    let expected = json!({
        "input_token_count": 8, "output_token_count": 16, "total_token_count": 24,
        "test1": 20, "test2": 20, "test3": 30,
    });
    assert_eq!(sum(&first, &later), read(expected));
}

#[test]
fn test_usage_details_additional_counts() {
    assert_eq!(input(5).with("test", 1).get("test"), Some(1));
}

#[test]
fn test_usage_details_add_with_none_and_type_errors() {
    assert_eq!(sum(&input(1), &UsageDetails::new()), input(1));
    assert_eq!(sum(&UsageDetails::new(), &input(1)), input(1));
}

#[test]
fn test_usage_details_add_skips_non_int() {
    let first = read(json!({"input_token_count": 10, "other": "test", "flag": true}));
    let later = read(json!({"input_token_count": 10, "another": "test", "flag": 5}));
    let total = sum(&first, &later);
    assert_eq!(total, input(20));
    assert!(!total.contains("flag"));
}

#[test]
fn test_usage_details_add_with_none_returns_copy() {
    let usage = input(1);
    let mut total = sum(&usage, &UsageDetails::new());
    total.set(UsageDetails::INPUT, 2);
    assert_eq!(usage, input(1));
}

#[test]
fn test_usage_details_add_with_none_filters_booleans_and_non_ints() {
    let usage = read(json!({"input_token_count": 5, "flag": true, "text": "skip_me"}));
    assert_eq!(sum(&usage, &UsageDetails::new()), input(5));
    assert_eq!(sum(&UsageDetails::new(), &usage), input(5));
}

#[test]
fn test_usage_details_add_both_none_returns_empty() {
    assert!(sum(&UsageDetails::new(), &UsageDetails::new()).is_empty());
}

#[test]
fn test_usage_details_iadd_edge_cases() {
    let mut total = UsageDetails::new()
        .with(UsageDetails::INPUT, None)
        .with(UsageDetails::OUTPUT, 5)
        .with("custom1", 10);
    total += &input(3)
        .with(UsageDetails::OUTPUT, None)
        .with("custom2", 20);
    assert_eq!(
        total,
        input(3)
            .with(UsageDetails::OUTPUT, 5)
            .with("custom1", 10)
            .with("custom2", 20)
    );

    let mut total = input(1).with("shared_count", 5);
    total += &input(2).with("shared_count", 15);
    assert_eq!(total, input(3).with("shared_count", 20));
}

#[test]
fn test_content_add_usage_content() {
    let first = Content::usage(input(100).with(UsageDetails::OUTPUT, 50));
    let later = Content::usage(input(200).with(UsageDetails::OUTPUT, 100));
    let sum = add(&with_raw(first, &["raw1"]), &with_raw(later, &["raw2"]));
    assert_eq!(sum.type_name(), "usage");
    assert_eq!(
        sum.as_usage(),
        Some(&input(300).with(UsageDetails::OUTPUT, 150))
    );
    assert_eq!(raw_texts(&sum), ["raw1", "raw2"]);
}

#[test]
fn test_content_replace_usage_content() {
    let first = Content::usage(input(100).with(UsageDetails::OUTPUT, 50));
    let snapshot = input(20).with(UsageDetails::OUTPUT, 10);
    let later = replacing(Content::usage(snapshot.clone()));
    let sum = add(&first.with_merge_mode(MergeMode::Append), &later);
    assert_eq!(sum.as_usage(), Some(&snapshot));
    assert_eq!(sum.merge_mode, Some(MergeMode::Replace));
}

#[test]
fn test_response_usage_replace_snapshot() {
    let first = Content::usage(input(100)).with_merge_mode(MergeMode::Append);
    let later = replacing(Content::usage(input(20)));
    let updates = [first, later].map(|content| ChatResponseUpdate::new(vec![content]));
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.usage_details, Some(input(20)));
}

#[test]
fn test_content_add_usage_content_with_none_raw_representation() {
    let later = with_raw(
        Content::usage(UsageDetails::new().with(UsageDetails::OUTPUT, 50)),
        &["raw2"],
    );
    assert_eq!(
        raw_texts(&add(&Content::usage(input(100)), &later)),
        ["raw2"]
    );
}

#[test]
fn test_content_add_usage_content_non_integer_values() {
    let first = Content::usage(read(json!({"model": "gpt-4", "count": 10})));
    let later = Content::usage(read(json!({"model": "gpt-3.5", "count": 20})));
    let sum = add(&first, &later);
    assert_eq!(sum.as_usage(), Some(&UsageDetails::new().with("count", 30)));
}
