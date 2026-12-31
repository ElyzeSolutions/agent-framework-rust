//! A summary that compaction makes stays for the rest of the run.
//!
//! In Python the summaries are in the messages of the answer. Here the answer has only new messages, and the whole conversation with its
//! summaries is in `LoopAnswer::conversation`.

use std::sync::Arc;

use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{ChatResponse, Content, FinishReason, JsonMap, Message};
use agent_framework_core::{
    ChatContext, ChatRequest, MiddlewareSet, Tool, ToolCall, ToolContext, ToolError, from_fn,
};
use agent_framework_engine::{LoopAnswer, RunEnd};
use agent_framework_testkit::{
    FakeClient, Play, answer, contents, kinds, options, say, tool, update,
};
use serde_json::json;

use super::strategies::{SummarizeResults, is_summary};
use super::{compacts, conversation, weather, weather_call};
use crate::chains::Pass;

const PLACES: [(&str, &str); 3] = [
    ("call_1", "London"),
    ("call_2", "Paris"),
    ("call_3", "Tokyo"),
];

fn calls(call_id: &str, location: &str) -> ChatResponse {
    answer(vec![weather_call(call_id, location)])
}

/// The model asks for the weather at three places.
fn three_calls() -> FakeClient {
    FakeClient::new(PLACES.map(|(call_id, location)| calls(call_id, location)))
}

fn play(client: &FakeClient, tools: &[Tool], model_calls: u32) -> Play {
    let question = Message::user("What is the weather in London?");
    let play = Play::new(client, options(tools)).config(compacts(SummarizeResults));
    play.messages(vec![question])
        .config(|config| config.limits.model_calls = model_calls)
}

/// Puts the messages of before back after the call.
fn restores() -> MiddlewareSet {
    let restore = from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            let original = context.request.messages.clone();
            next.run(context).await?;
            context.request.messages = original;
            Ok(())
        })
    });
    MiddlewareSet::new().with_chat(restore)
}

/// Makes a new list of the same messages. The new ones stand for the old ones.
fn rebuilds() -> MiddlewareSet {
    let rebuild = from_fn(|context: &mut ChatContext, next| {
        let messages = &mut context.request.messages;
        for index in 0..messages.len() {
            let message = Arc::clone(&messages.entries()[index].message);
            messages.replace(index, message);
        }
        Box::pin(async move { next.run(context).await })
    });
    MiddlewareSet::new().with_chat(rebuild)
}

fn summaries(request: &ChatRequest) -> Vec<String> {
    let texts = request.messages.visible().map(Message::text);
    texts.filter(|text| is_summary(text)).collect()
}

/// The last request has a summary of each older call.
fn has_both(client: &FakeClient) {
    let requests = client.requests();
    let expected = [
        "[Tool results: Weather in London: sunny]",
        "[Tool results: Weather in Paris: sunny]",
    ];
    assert_eq!(summaries(requests.last().unwrap()), expected);
}

#[tokio::test]
async fn test_function_loop_persists_inserted_summaries_across_iterations() {
    let sets = [
        MiddlewareSet::new(),
        MiddlewareSet::new().with_chat(Pass),
        rebuilds(),
        restores(),
    ];
    for middleware in sets {
        let client = three_calls();
        let play = play(&client, &[weather()], 3);
        let play = play.config(|config| config.middleware = middleware);
        play.whole().await.unwrap();
        assert_eq!(client.calls(), 4);
        has_both(&client);
    }
}

#[tokio::test]
async fn test_function_loop_persists_inserted_summaries_across_iterations_streaming() {
    for middleware in [MiddlewareSet::new(), MiddlewareSet::new().with_chat(Pass)] {
        let client = FakeClient::new(PLACES.map(|(call_id, location)| {
            let mut update = update(vec![weather_call(call_id, location)]);
            update.finish_reason = Some(FinishReason::STOP);
            vec![update]
        }));
        let play = play(&client, &[weather()], 3);
        let play = play.config(|config| config.middleware = middleware);
        assert!(play.stream().await.end.is_ok());
        has_both(&client);
    }
}

/// The place of the first message with this call, and whether all messages of the call are hidden.
fn place_of(answer: &LoopAnswer, call_id: &str) -> (usize, bool) {
    let entries = answer.conversation.entries();
    let belongs = |message: &Message| {
        contents([message]).into_iter().any(|content| {
            let call = content.as_function_call().map(|call| &call.call_id);
            let result = content.as_function_result().map(|result| &result.call_id);
            call.or(result).is_some_and(|id| id == call_id)
        })
    };
    let mut places = entries.iter().enumerate();
    let (first, _) = places.find(|(_, entry)| belongs(&entry.message)).unwrap();
    let mut all = entries.iter().filter(|entry| belongs(&entry.message));
    (first, all.all(Entry::is_excluded))
}

fn summary_places(answer: &LoopAnswer) -> Vec<usize> {
    let all = conversation(answer).into_iter().enumerate();
    all.filter(|(_, (text, _))| is_summary(text))
        .map(|(index, _)| index)
        .collect()
}

#[tokio::test]
async fn test_function_loop_returns_compaction_summaries_in_final_response() {
    let [first, second, _] = PLACES.map(|(call_id, location)| calls(call_id, location));
    let client = FakeClient::new([first, second, say("done")]);
    let answer = play(&client, &[weather()], 3).whole().await.unwrap();
    assert_eq!(answer.response.messages.last().unwrap().text(), "done");
    let [summary] = summary_places(&answer).try_into().unwrap();
    assert!(conversation(&answer)[summary].0.contains("London"));
    let (first, is_hidden) = place_of(&answer, "call_1");
    assert_eq!((summary + 1, true), (first, is_hidden));
    assert!(!place_of(&answer, "call_2").1);
}

#[tokio::test]
async fn test_function_loop_returns_compaction_summaries_when_iteration_budget_exhausted() {
    let answer = play(&three_calls(), &[weather()], 3).whole().await.unwrap();
    let [london, paris] = summary_places(&answer).try_into().unwrap();
    let all = conversation(&answer);
    assert!(all[london].0.contains("London"));
    assert!(all[paris].0.contains("Paris"));
    assert_eq!(place_of(&answer, "call_1"), (london + 1, true));
    assert_eq!(place_of(&answer, "call_2"), (paris + 1, true));
}

/// Ends the run in the place of the tool.
fn terminates() -> MiddlewareSet {
    let end = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            if call.tool().name() == "terminal_tool" {
                call.output = Some(vec![Content::text("terminated by middleware")]);
                return Err(ToolError::EndRun(None));
            }
            next.run(call).await
        })
    });
    MiddlewareSet::new().with_tool(end)
}

#[tokio::test]
async fn test_function_loop_returns_compacted_transcript_on_early_terminal_exit() {
    let never = || tool("terminal_tool", &[], |_| "should not execute".to_owned());
    let consent = |_: JsonMap, _: ToolContext| {
        let request = Content::consent_request("https://example.com/consent");
        std::future::ready(Err::<String, _>(ToolError::NeedsInput(vec![request])))
    };
    let schema = json!({"type": "object"});
    let consent = Tool::with_schema("terminal_tool", "", schema, consent);
    let none = MiddlewareSet::new;
    let cases: [(Tool, MiddlewareSet, RunEnd, &[&str]); 3] = [
        (
            never().needs_approval(),
            none(),
            RunEnd::Paused,
            &["function_call", "function_approval_request"],
        ),
        (
            consent,
            none(),
            RunEnd::Paused,
            &["function_call", "function_result", "oauth_consent_request"],
        ),
        (
            never(),
            terminates(),
            RunEnd::EndedByTool,
            &["function_call", "function_result"],
        ),
    ];
    for (terminal, middleware, end, expected) in cases {
        let [first, second, _] = PLACES.map(|(call_id, location)| calls(call_id, location));
        let last = Content::function_call("call_terminal", "terminal_tool", "{}");
        let client = FakeClient::new([first, second, answer(vec![last])]);
        let play = play(&client, &[weather(), terminal.clone()], 4).middleware(middleware);
        let answer = play.whole().await.unwrap();
        assert_eq!(
            (answer.end, terminal.call_count()),
            (end, u32::from(expected.len() == 3))
        );
        let [summary] = summary_places(&answer).try_into().unwrap();
        assert!(conversation(&answer)[summary].0.contains("London"));
        assert_eq!(place_of(&answer, "call_1"), (summary + 1, true));
        // The two calls before, with their results, and then the last one.
        let kinds = kinds(&answer.response.messages);
        let pair = ["function_call", "function_result"];
        assert_eq!(kinds, [&pair[..], &pair[..], expected].concat());
    }
}

#[tokio::test]
async fn test_function_loop_compaction_conversation_id_mode_does_not_resend_history() {
    for middleware in [MiddlewareSet::new(), MiddlewareSet::new().with_chat(Pass)] {
        let client = FakeClient::new(PLACES.map(|(call_id, location)| {
            let mut response = calls(call_id, location);
            response.conversation_id = Some("conv_1".to_owned());
            response
        }));
        let play = play(&client, &[weather()], 3);
        let play = play.config(|config| config.middleware = middleware);
        play.whole().await.unwrap();
        for request in &client.requests()[1..] {
            assert_eq!(kinds(request.messages.visible()), ["function_result"]);
        }
    }
}
