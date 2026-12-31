//! Which span is in which one.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::names;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    AgentContext, AgentExt as _, ChatOptions, MiddlewareSet, Tool, from_fn,
};
use agent_framework_testkit::{FakeClient, Play, in_time, options, say};
use futures_util::StreamExt as _;
use serde_json::json;
use tracing::Instrument as _;

use super::{Probe, agent, costs, wants, wants_weather, weather};

/// Runs, with a stream or without, until the whole answer is there.
async fn run(probe: &Probe, agent: &agent_framework_agent::ChatAgent, is_streamed: bool) {
    let run = agent.run("Test message").value(probe.telemetry.clone());
    if is_streamed {
        let mut stream = run.stream();
        while let Some(update) = in_time(stream.next()).await {
            update.unwrap();
        }
        in_time(stream.finish()).await.unwrap();
    } else {
        in_time(run).await.unwrap();
    }
}

/// The time of a middleware is not the time of the agent.
#[tokio::test]
async fn test_agent_middleware_wraps_agent_telemetry() {
    let probe = Probe::new(false);
    let client = FakeClient::new([say("Hello")]);
    let middleware = from_fn(|context: &mut AgentContext, next| {
        let span = tracing::info_span!("middleware");
        Box::pin(async move { next.run(context).instrument(span).await })
    });
    let middleware = MiddlewareSet::new().with_agent(middleware);
    let agent = agent(&client).middleware(middleware).build().unwrap();
    run(&probe, &agent, false).await;
    let outer = probe.recording.span("middleware");
    assert!(outer.is_first());
    assert!(probe.run().is_in(&outer));
}

#[tokio::test]
async fn test_layer_ordering_span_sequence_with_function_calling() {
    let probe = Probe::new(false);
    let client = FakeClient::new([wants_weather(), say("The weather in Seattle is sunny!")]);
    let telemetry = probe.telemetry.clone();
    let play = Play::new(&client, options(&[weather()])).request(|request| {
        request.values = std::mem::take(&mut request.values).with(telemetry);
    });
    play.whole().await.unwrap();
    assert_eq!(client.calls(), 2);
    let spans = probe.recording.spans();
    let names: Vec<_> = spans
        .iter()
        .map(|span| span.name.split(' ').next().unwrap())
        .collect();
    assert_eq!(names, ["chat", "execute_tool", "chat"]);
    assert_eq!(
        spans[1].get(names::TOOL_NAME).as_deref(),
        Some("get_weather")
    );
    // Each one ends before the next one starts.
    let ends: Vec<_> = spans.iter().map(|span| span.end.unwrap()).collect();
    assert!(ends.is_sorted(), "{ends:?}");
}

#[tokio::test]
async fn test_agent_and_chat_spans_do_not_duplicate_response_telemetry() {
    for is_streamed in [false, true] {
        let probe = Probe::new(false);
        let mut response = costs(say("Nested response"), 11, 22);
        response.response_id = Some("nested_resp_123".to_owned());
        let agent = agent(&FakeClient::new([response])).build().unwrap();
        run(&probe, &agent, is_streamed).await;
        assert_eq!(probe.recording.spans().len(), 2);
        let chat = &probe.spans("chat")[0];
        let id = chat.get(names::RESPONSE_ID);
        assert_eq!(id.as_deref(), Some("nested_resp_123"));
        let run = probe.run();
        assert_eq!(run.get(names::RESPONSE_ID), None);
        for span in [chat, &run] {
            assert_eq!(span.get(names::INPUT_TOKENS).as_deref(), Some("11"));
            assert_eq!(span.get(names::OUTPUT_TOKENS).as_deref(), Some("22"));
        }
    }
}

#[tokio::test]
async fn test_chat_span_nested_under_agent_span() {
    for is_streamed in [false, true] {
        let probe = Probe::new(false);
        let client = FakeClient::new([costs(say("Hello world"), 3, 4)]);
        run(&probe, &agent(&client).build().unwrap(), is_streamed).await;
        assert_eq!(probe.recording.spans().len(), 2);
        let run = probe.run();
        assert!(run.is_first());
        assert!(probe.spans("chat")[0].is_in(&run));
    }
}

#[tokio::test]
async fn test_function_call_spans_nested_under_agent_span() {
    for is_streamed in [false, true] {
        let probe = Probe::new(false);
        let client = FakeClient::new([wants_weather(), say("The weather in Seattle is sunny!")]);
        let agent = agent(&client).tools(weather()).build().unwrap();
        run(&probe, &agent, is_streamed).await;
        let run = probe.run();
        assert!(run.is_first());
        let (chats, tools) = (probe.spans("chat"), probe.spans("execute_tool"));
        assert_eq!((chats.len(), tools.len()), (2, 1));
        assert!(chats.iter().chain(&tools).all(|span| span.is_in(&run)));
    }
}

/// Both tools work at the same time, in tasks of their own.
#[tokio::test]
async fn test_parallel_function_call_spans_nested_under_agent_span() {
    let probe = Probe::new(false);
    let both = Arc::new(tokio::sync::Barrier::new(2));
    let meets = |name: &str| {
        let both = Arc::clone(&both);
        let schema = json!({"type": "object", "properties": {}});
        Tool::with_schema(name, "Parallel tool", schema, move |_: JsonMap, _| {
            let both = Arc::clone(&both);
            async move {
                both.wait().await;
                tokio::time::sleep(Duration::from_millis(1)).await;
                "done"
            }
        })
    };
    let options = ChatOptions {
        tools: vec![meets("first_tool"), meets("second_tool")],
        ..ChatOptions::default()
    };
    let calls = [
        ("call_first", "first_tool", "{}"),
        ("call_second", "second_tool", "{}"),
    ];
    let client = FakeClient::new([wants(&calls), say("Both tools completed.")]);
    let agent = agent(&client).options(&options).build().unwrap();
    run(&probe, &agent, false).await;
    let run = probe.run();
    let tools = probe.spans("execute_tool");
    let mut names: Vec<_> = tools
        .iter()
        .map(|span| span.get(names::TOOL_NAME).unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["first_tool", "second_tool"]);
    assert!(tools.iter().all(|span| span.is_in(&run)));
}
