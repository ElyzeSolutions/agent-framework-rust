//! The host of the program runs some tools. The run pauses, and the caller gets the call.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{
    FakeClient, Play, answer, contents, options, results, say, tool, update,
};
use serde_json::json;
use tokio::sync::Barrier;

use super::{call, empty_call, function_calls, processed};

fn host_func() -> Tool {
    Tool::declaration(
        "host_func",
        "Handled by the caller",
        json!({"type": "object"}),
    )
}

/// The ids of the calls that the caller must run.
fn pauses<'a>(contents: impl IntoIterator<Item = &'a Content>) -> Vec<&'a str> {
    let waiting = contents
        .into_iter()
        .filter(|content| content.user_input_request);
    let calls = waiting.filter_map(Content::as_function_call);
    calls.map(|call| call.call_id.as_str()).collect()
}

/// A call of the host beside two calls of the program.
fn batch() -> FakeClient {
    FakeClient::new([answer(vec![
        empty_call("host", "host_func"),
        empty_call("first", "first_func"),
        empty_call("second", "second_func"),
    ])])
}

const RESULTS: [(&str, &str); 2] = [("first", "first result"), ("second", "second result")];

#[tokio::test]
async fn test_function_invocation_config_additional_tools() {
    let visible = tool("visible_function", &["arg1"], processed);
    let hidden = tool("hidden_function", &["arg1"], processed);
    let client = FakeClient::new([
        answer(vec![call("1", "hidden_function", "value1")]),
        say("done"),
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&visible)));
    let answer = play
        .config(|config| config.host_tools.push(hidden.clone()))
        .whole()
        .await
        .unwrap();
    assert_eq!((visible.call_count(), hidden.call_count()), (0, 0));
    assert_eq!(answer.end, RunEnd::Paused);
    let calls = function_calls(&answer.response.messages);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "hidden_function");
    assert_eq!(pauses(contents(&answer.response.messages)), ["1"]);
}

#[tokio::test]
async fn test_declaration_only_tool() {
    let schema =
        json!({"type": "object", "properties": {"arg1": {"type": "string"}}, "required": ["arg1"]});
    let tool = Tool::declaration("declaration_func", "Runs in the host.", schema);
    let client = FakeClient::new([
        answer(vec![call("1", "declaration_func", "value1")]),
        say("done"),
    ]);
    let answer = Play::new(&client, options(&[tool])).whole().await.unwrap();
    assert_eq!((answer.end, client.calls()), (RunEnd::Paused, 1));
    assert_eq!(pauses(contents(&answer.response.messages)), ["1"]);
    assert_eq!(results(&answer.response.messages), []);
}

#[tokio::test]
async fn test_sessionless_mixed_declaration_only_batch_executes_siblings_sequentially() {
    let order: Arc<Mutex<Vec<String>>> = Arc::default();
    let slow = |name: &'static str| {
        let order = Arc::clone(&order);
        let schema = json!({"type": "object"});
        Tool::with_schema(format!("{name}_func"), "", schema, move |_: JsonMap, _| {
            let order = Arc::clone(&order);
            async move {
                order.lock().unwrap().push(format!("{name}_start"));
                tokio::task::yield_now().await;
                order.lock().unwrap().push(format!("{name}_end"));
                format!("{name} result")
            }
        })
    };
    let client = batch();
    let play = Play::new(
        &client,
        options(&[host_func(), slow("first"), slow("second")]),
    );
    let play = play.config(|config| config.is_parallel = false);
    let response = play.whole().await.unwrap().response;
    let expected = ["first_start", "first_end", "second_start", "second_end"];
    assert_eq!(*order.lock().unwrap(), expected);
    assert_eq!(pauses(contents(&response.messages)), ["host"]);
    assert_eq!(results(&response.messages), RESULTS);
}

#[tokio::test]
async fn test_sessionless_mixed_declaration_only_batch_executes_siblings_concurrently() {
    let both = Arc::new(Barrier::new(2));
    let started: Arc<Mutex<Vec<&str>>> = Arc::default();
    let waiting = |name: &'static str| {
        let (both, started) = (Arc::clone(&both), Arc::clone(&started));
        let schema = json!({"type": "object"});
        Tool::with_schema(format!("{name}_func"), "", schema, move |_: JsonMap, _| {
            let both = Arc::clone(&both);
            started.lock().unwrap().push(name);
            async move {
                // Each one ends only when the other one runs too.
                let limit = Duration::from_secs(5);
                tokio::time::timeout(limit, both.wait()).await?;
                Ok::<_, agent_framework_core::ToolError>(format!("{name} result"))
            }
        })
    };
    let client = batch();
    let play = Play::new(
        &client,
        options(&[host_func(), waiting("first"), waiting("second")]),
    );
    let response = play.whole().await.unwrap().response;
    assert_eq!(*started.lock().unwrap(), ["first", "second"]);
    assert_eq!(results(&response.messages), RESULTS);
}

#[tokio::test]
async fn test_streaming_sessionless_mixed_declaration_only_batch_returns_pause_and_result() {
    let local = tool("local_func", &[], |_| "local result".to_owned());
    let calls = vec![
        empty_call("host", "host_func"),
        empty_call("local", "local_func"),
    ];
    let client = FakeClient::new([vec![update(calls)]]);
    let play = Play::new(&client, options(&[host_func(), local.clone()]));
    let played = play.stream().await;
    assert_eq!(local.call_count(), 1);
    assert_eq!(pauses(played.contents()), ["host"]);
    let shown = played.contents().filter_map(Content::as_function_result);
    let shown: Vec<_> = shown
        .map(|result| (result.call_id.as_str(), result.text()))
        .collect();
    assert_eq!(shown, [("local", "local result")]);
    let messages = &played.response().messages;
    assert_eq!(pauses(contents(messages)), ["host"]);
    assert_eq!(results(messages), [("local", "local result")]);
}

#[tokio::test]
async fn test_streaming_declaration_only_tool_preserves_metadata_without_duplicate_arguments() {
    let split: &[&str] = &[r#"{"location":"#, r#""Seattle"}"#];
    let single: &[&str] = &[r#"{"location":"Seattle"}"#];
    for chunks in [split, single] {
        let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
        let tool = Tool::declaration("get_weather", "Get the weather", schema);
        let parts = chunks.iter().enumerate().map(|(place, arguments)| {
            let name = if place == 0 { "get_weather" } else { "" };
            update(vec![Content::function_call(
                "call_weather",
                name,
                *arguments,
            )])
        });
        let client = FakeClient::new([parts.collect::<Vec<_>>()]);
        let played = Play::new(&client, options(&[tool])).stream().await;
        let shown: Vec<_> = played
            .contents()
            .filter_map(|content| Some((content.as_function_call()?, content.user_input_request)))
            .collect();
        let waiting: Vec<_> = shown.iter().filter(|(_, is_waiting)| *is_waiting).collect();
        assert_eq!(waiting.len(), 1);
        // The reader has the arguments already.
        assert_eq!(waiting[0].0.arguments, None);
        let id = waiting[0].0.id.clone().unwrap();
        assert_eq!(shown.len(), chunks.len() + 1);
        assert!(shown.iter().all(|(call, _)| call.id.as_ref() == Some(&id)));
        let messages = &played.response().messages;
        let calls = function_calls(messages);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].arguments, Some(single[0].into()));
        assert_eq!(calls[0].id.as_ref(), Some(&id));
        assert_eq!(pauses(contents(messages)), ["call_weather"]);
    }
}
