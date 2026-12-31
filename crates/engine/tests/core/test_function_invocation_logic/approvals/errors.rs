//! An approved tool can fail as each other tool can.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::FunctionResult;
use agent_framework_core::{Session, Tool};
use agent_framework_testkit::{FakeClient, Play, answer, failing_tool, options, say};

use super::super::call;
use super::{asked, user, yes};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Number {
    arg1: i64,
}

/// Approves the one call of this tool. The answer is its result.
async fn approved(tool: &Tool, argument: &str, has_details: bool) -> FunctionResult {
    let client = FakeClient::new([answer(vec![call("1", tool.name(), argument)]), say("done")]);
    let session = Session::new();
    let play = || {
        let play = Play::new(&client, options(std::slice::from_ref(tool))).session(&session);
        play.config(|config| config.shows_errors_to_model = has_details)
    };
    let mut messages = play().whole().await.unwrap().response.messages;
    let request = asked(&messages).remove(0);
    messages.push(user(vec![yes(&request)]));
    let end = play().messages(messages).whole().await.unwrap();
    end.response.messages[0].contents[0]
        .as_function_result()
        .unwrap()
        .clone()
}

#[tokio::test]
async fn test_approved_function_call_with_error_without_detailed_errors() {
    let tool = failing_tool("error_func", "Specific error from approved function").needs_approval();
    let result = approved(&tool, "value1", false).await;
    assert_eq!(tool.call_count(), 1);
    assert_eq!(result.text(), "Error: Function failed.");
    assert!(result.exception.is_some());
}

#[tokio::test]
async fn test_approved_function_call_with_error_with_detailed_errors() {
    let tool = failing_tool("error_func", "Specific error from approved function").needs_approval();
    let result = approved(&tool, "value1", true).await;
    assert_eq!(tool.call_count(), 1);
    let expected = "Error: Function failed. Exception: Specific error from approved function";
    assert_eq!(result.text(), expected);
    assert!(result.exception.is_some());
}

#[tokio::test]
async fn test_approved_function_call_with_validation_error() {
    let ran = Arc::new(AtomicBool::new(false));
    let mark = Arc::clone(&ran);
    let run = move |number: Number| {
        mark.store(true, Ordering::SeqCst);
        std::future::ready(format!("Got {}", number.arg1))
    };
    let tool = Tool::new("typed_func", "", run).needs_approval();
    let result = approved(&tool, "not_an_int", true).await;
    assert!(!ran.load(Ordering::SeqCst));
    assert!(
        result.text().contains("Argument parsing failed"),
        "{}",
        result.text()
    );
    assert!(result.exception.is_some());
}
