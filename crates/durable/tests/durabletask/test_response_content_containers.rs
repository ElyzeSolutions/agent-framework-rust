//! Answers whose messages have a wrong form. The error never shows a part of them.

use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::test_executors::one_call::{ask, request, response};

const PRIVATE: &str = "SYNTHETIC_PRIVATE_4711";

fn with(contents: &Value) -> Value {
    json!({"messages": [{"role": "assistant", "contents": contents}]})
}

async fn fails(raw: Value) {
    let logs = Logs::start();
    let played = ask(request(true), Ok(raw.clone())).await;
    assert!(played.failure().contains("not an answer"), "{raw}");
    assert!(!played.failure().contains(PRIVATE));
    assert!(logs.texts().iter().all(|line| !line.contains(PRIVATE)));
}

#[tokio::test]
async fn test_invalid_contents_containers_fail_without_changing_input() {
    for contents in [
        json!({"private": PRIVATE}),
        json!(true),
        json!(false),
        json!(0),
        json!(1.5),
    ] {
        fails(with(&contents)).await;
    }
}

#[tokio::test]
async fn test_a_content_object_is_not_a_sequence_of_its_field_names() {
    // Here one content without its list is one content.
    let raw = with(&json!({"type": "text", "text": "hello"}));
    let played = ask(request(true), Ok(raw)).await;
    assert_eq!(response(&played).text(), "hello");
}

#[tokio::test]
async fn test_constructor_inputs_and_real_core_json_remain_compatible() {
    for (contents, texts) in [
        (json!([]), vec![]),
        (json!([{"type": "text", "text": "hello"}]), vec!["hello"]),
        (json!(["hello"]), vec!["hello"]),
        (json!(["hello", "world"]), vec!["hello", "world"]),
    ] {
        let played = ask(request(true), Ok(with(&contents))).await;
        let answer = response(&played);
        let found: Vec<_> = answer.messages[0]
            .contents
            .iter()
            .filter_map(|content| content.as_text())
            .collect();
        assert_eq!(found, texts);
    }
}

#[tokio::test]
async fn test_malformed_nested_content_keeps_its_private_value_error() {
    let invalid = json!({"type": {"private": PRIVATE}, "text": PRIVATE});
    for content in [
        invalid.clone(),
        json!({"type": "function_approval_request", "id": "a", "function_call": invalid}),
        json!({"type": "function_result", "call_id": "c", "items": [invalid]}),
        json!({"type": "code_interpreter_tool_result", "outputs": [invalid]}),
    ] {
        fails(with(&json!([content]))).await;
    }
}

#[tokio::test]
async fn test_real_sdk_tasks_fail_malformed_delivery_without_logging_payload() {
    fails(with(&json!({PRIVATE: "hello"}))).await;
}
