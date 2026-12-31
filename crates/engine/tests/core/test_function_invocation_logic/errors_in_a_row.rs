//! After too many failed batches in a row, the model must answer without tools.

use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolError};
use agent_framework_testkit::{FakeClient, Play, answer, failing_tool, options, say, update};
use serde_json::json;

use super::{arg, call, empty_call};

/// A tool whose first call fails.
fn sometimes_fails() -> Tool {
    let calls = AtomicU32::new(0);
    let schema = json!({"type": "object", "properties": {"arg1": {"type": "string"}}});
    Tool::with_schema(
        "sometimes_fails",
        "",
        schema,
        move |arguments: JsonMap, _| {
            std::future::ready(if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(ToolError::message("First call fails"))
            } else {
                Ok(format!("Success {}", arg(&arguments, "arg1")))
            })
        },
    )
}

/// For each result: whether it is an error.
fn failures<'a>(contents: impl IntoIterator<Item = &'a Content>) -> Vec<bool> {
    let results = contents.into_iter().filter_map(Content::as_function_result);
    results.map(|result| result.exception.is_some()).collect()
}

#[tokio::test]
async fn test_error_recovery_resets_counter() {
    let tool = sometimes_fails();
    let client = FakeClient::new([
        answer(vec![call("1", "sometimes_fails", "value1")]),
        answer(vec![call("2", "sometimes_fails", "value2")]),
        say("done"),
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let play = play.config(|config| config.limits.model_calls = 3);
    let response = play.whole().await.unwrap().response;
    let contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    assert_eq!(failures(contents), [true, false]);
    assert_eq!(tool.call_count(), 2);
}

#[tokio::test]
async fn test_streaming_function_invocation_config_max_consecutive_errors() {
    let tool = failing_tool("error_function", "Function error");
    let round = |id: &str| vec![update(vec![empty_call(id, "error_function")])];
    let client = FakeClient::new([round("1"), round("2"), round("3")]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool))).config(|config| {
        config.limits.model_calls = 10;
        config.limits.failed_batches = 2;
    });
    let played = play.stream().await;
    assert_eq!(failures(played.contents()), [true, true]);
    let calls = played
        .contents()
        .filter(|content| content.as_function_call().is_some());
    assert_eq!(calls.count(), 2);
}

#[tokio::test]
async fn test_streaming_error_recovery_resets_counter() {
    let tool = sometimes_fails();
    let client = FakeClient::new([
        vec![update(vec![call("1", "sometimes_fails", "value1")])],
        vec![update(vec![call("2", "sometimes_fails", "value2")])],
        vec![update(vec![Content::text("done")])],
    ]);
    let played = Play::new(&client, options(std::slice::from_ref(&tool)))
        .stream()
        .await;
    assert_eq!(failures(played.contents()), [true, false]);
    assert_eq!(tool.call_count(), 2);
}
