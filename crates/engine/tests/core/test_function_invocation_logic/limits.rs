//! The limits of a run, and the last answer without tools.

use std::collections::BTreeSet;

use agent_framework_core::types::{Content, JsonMap, Message};
use agent_framework_core::{FinalReason, Tool, ToolMode};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{
    BROKE_OUT, FakeClient, Play, answer, options, results, say, tool, update,
};

use super::{FALLBACK, arg, call, function_calls, key_call, lookup, processed};

fn test_function() -> Tool {
    tool("test_function", &["arg1"], processed)
}

/// A model that calls the tool again and again.
fn calls(ids: &[&str]) -> FakeClient {
    let answers = ids
        .iter()
        .map(|id| answer(vec![call(id, "test_function", "v")]));
    FakeClient::new(answers)
}

/// The ids of all calls and of all results.
fn call_ids(messages: &[Message]) -> (BTreeSet<&str>, BTreeSet<&str>) {
    let calls = function_calls(messages).into_iter();
    let results = results(messages).into_iter();
    (
        calls.map(|call| call.call_id.as_str()).collect(),
        results.map(|(id, _)| id).collect(),
    )
}

fn play(client: &FakeClient, tool: &Tool, model_calls: u32) -> Play {
    let play = Play::new(client, options(std::slice::from_ref(tool)));
    play.config(|config| config.limits.model_calls = model_calls)
}

fn play_calls(client: &FakeClient, tool: &Tool, tool_calls: u32) -> Play {
    let limit = std::num::NonZeroU32::new(tool_calls);
    play(client, tool, 10).config(|config| config.limits.tool_calls = limit)
}

#[tokio::test]
async fn test_max_iterations_limit() {
    let tool = test_function();
    let client = calls(&["1", "2"]).then(say("giving up on tools"));
    let answer = play(&client, &tool, 1).whole().await.unwrap();
    assert_eq!(tool.call_count(), 1);
    assert_eq!(answer.response.messages.last().unwrap().text(), BROKE_OUT);
    assert_eq!(answer.end, RunEnd::Limited(FinalReason::ModelCalls));
}

#[tokio::test]
async fn test_max_iterations_no_orphaned_function_calls() {
    let tool = test_function();
    let client = calls(&["call_1", "call_2", "call_3"]);
    let response = play(&client, &tool, 2).whole().await.unwrap().response;
    let (calls, results) = call_ids(&response.messages);
    assert_eq!(calls, results);
    assert_eq!(tool.call_count(), 2);
}

#[tokio::test]
async fn test_max_iterations_makes_final_toolchoice_none_call() {
    let tool = test_function();
    let client = calls(&["call_1", "call_2"]).then(say("Final answer after giving up on tools."));
    let response = play(&client, &tool, 1).whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 1);
    let last = response.messages.last().unwrap();
    assert_eq!(function_calls([last]).len(), 0);
    assert_eq!(last.text(), BROKE_OUT);
    let requests = client.requests();
    let choice = requests
        .last()
        .unwrap()
        .options
        .tool_choice
        .as_ref()
        .unwrap();
    assert_eq!(choice.mode(), ToolMode::None);
}

#[tokio::test]
async fn test_max_iterations_blank_final_fallback_synthesizes_message() {
    let tool = test_function();
    let client = calls(&["call_1"]).with_final(answer(Vec::new()));
    let response = play(&client, &tool, 1).whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 1);
    let last = response.messages.last().unwrap();
    assert_eq!(
        (last.role.as_str(), last.text().as_str()),
        ("assistant", FALLBACK)
    );
    assert_eq!(function_calls([last]).len(), 0);
}

#[tokio::test]
async fn test_max_iterations_reasoning_only_final_fallback_synthesizes_message() {
    let tool = test_function();
    let client = calls(&["call_1"]).with_final(answer(vec![Content::reasoning("thinking")]));
    let response = play(&client, &tool, 1).whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 1);
    assert_eq!(response.messages.last().unwrap().text(), FALLBACK);
}

#[tokio::test]
async fn test_max_iterations_preserves_all_fcc_messages() {
    let tool = test_function();
    let client = calls(&["call_1", "call_2"]).then(say("Done"));
    let response = play(&client, &tool, 2).whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 2);
    let (calls, results) = call_ids(&response.messages);
    assert_eq!(calls, BTreeSet::from(["call_1", "call_2"]));
    assert_eq!(calls, results);
}

#[tokio::test]
async fn test_streaming_max_iterations_limit() {
    let tool = test_function();
    let parts = |id: &str, end: &str| {
        let first = Content::function_call(id, "test_function", r#"{"arg1":"#);
        vec![
            update(vec![first]),
            update(vec![Content::function_call(id, "", end)]),
        ]
    };
    let client = FakeClient::new([
        parts("1", r#""value1"}"#),
        parts("2", r#""value2"}"#),
        vec![update(vec![Content::text("giving up on tools")])],
    ]);
    let played = play(&client, &tool, 1).stream().await;
    assert_eq!(tool.call_count(), 1);
    let text: String = played.contents().filter_map(Content::as_text).collect();
    assert_eq!(text, BROKE_OUT);
}

#[tokio::test]
async fn test_streaming_max_iterations_blank_final_fallback_synthesizes_update() {
    let tool = test_function();
    let client = calls(&["call_1"]).with_final(Vec::new());
    let played = play(&client, &tool, 1).stream().await;
    assert_eq!(tool.call_count(), 1);
    let last = played.updates.last().unwrap();
    assert_eq!(last.role.as_ref().unwrap().as_str(), "assistant");
    assert_eq!(last.text(), FALLBACK);
}

#[tokio::test]
async fn test_max_function_calls_limits_parallel_invocations() {
    let run = |arguments: &JsonMap| format!("Result for {}", arg(arguments, "arg1"));
    let search = tool("search", &["arg1"], run);
    let batch = |ids: [&str; 3]| answer(ids.iter().map(|id| call(id, "search", id)).collect());
    let client = FakeClient::new([
        batch(["1a", "1b", "1c"]),
        batch(["2a", "2b", "2c"]),
        say("done"),
    ]);
    let answer = play_calls(&client, &search, 5).whole().await.unwrap();
    // The second batch passes the limit, but it started under the limit. So it runs to its end.
    assert_eq!(search.call_count(), 6);
    assert_eq!(answer.response.messages.last().unwrap().text(), BROKE_OUT);
    assert_eq!(answer.end, RunEnd::Limited(FinalReason::ToolCalls));
}

#[tokio::test]
async fn test_max_function_calls_single_calls_per_iteration() {
    let tool = lookup();
    let answers = ["a", "b", "c"].map(|key| answer(vec![key_call(key, key)]));
    let client = FakeClient::new(answers).then(say("all done"));
    let response = play_calls(&client, &tool, 2)
        .whole()
        .await
        .unwrap()
        .response;
    assert_eq!(tool.call_count(), 2);
    assert_eq!(response.messages.last().unwrap().text(), BROKE_OUT);
}

#[tokio::test]
async fn test_max_function_calls_blank_final_fallback_synthesizes_message() {
    let tool = lookup();
    let client = FakeClient::new([answer(vec![key_call("call_1", "a")])]);
    let client = client.with_final(answer(Vec::new()));
    let response = play_calls(&client, &tool, 1)
        .whole()
        .await
        .unwrap()
        .response;
    assert_eq!(tool.call_count(), 1);
    let last = response.messages.last().unwrap();
    assert_eq!(
        (last.role.as_str(), last.text().as_str()),
        ("assistant", FALLBACK)
    );
    assert_eq!(function_calls([last]).len(), 0);
}

#[tokio::test]
async fn test_max_function_calls_none_means_unlimited() {
    let tool = test_function();
    let client = calls(&["0", "1", "2", "3", "4"]).then(say("finished"));
    let play = play(&client, &tool, 10).config(|config| config.limits.tool_calls = None);
    let response = play.whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 5);
    assert_eq!(response.messages.last().unwrap().text(), "finished");
}

#[tokio::test]
async fn test_streaming_max_function_calls_blank_final_fallback_synthesizes_update() {
    let tool = lookup();
    let client = FakeClient::new([vec![update(vec![key_call("call_1", "a")])]]);
    let client = client.with_final(Vec::new());
    let played = play_calls(&client, &tool, 1).stream().await;
    assert_eq!(tool.call_count(), 1);
    let last = played.updates.last().unwrap();
    assert_eq!(last.role.as_ref().unwrap().as_str(), "assistant");
    assert_eq!(last.text(), FALLBACK);
}
