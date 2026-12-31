//! `OpenTelemetryAgentTests.cs`: the spans of the requests that an agent sends.

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{ChatResponse, UsageDetails};
use agent_framework_testkit::{FakeClient, Recorder, in_time, say};
use futures_util::StreamExt as _;

async fn has_only_the_run(is_streamed: bool) {
    let recording = Recorder::start();
    let answer = ChatResponse {
        usage_details: Some(UsageDetails::new().with(UsageDetails::INPUT, 7)),
        ..say("ok")
    };
    let agent = ChatAgent::builder(FakeClient::new([answer]));
    let agent = agent.tool_loop(|config| config.observes_requests = false);
    let agent = agent.build().unwrap();
    let run = agent.run("hi").value(recording.telemetry(&[]).unwrap());
    if is_streamed {
        let mut stream = run.stream();
        while let Some(update) = in_time(stream.next()).await {
            update.unwrap();
        }
    } else {
        in_time(run).await.unwrap();
    }
    let spans = recording.spans();
    assert_eq!(spans.len(), 1);
    assert!(spans[0].name.starts_with("invoke_agent"));
    // The run still knows its tokens.
    assert_eq!(spans[0].get(names::INPUT_TOKENS).as_deref(), Some("7"));
}

#[tokio::test]
async fn auto_wire_chat_client_disabled_does_not_emit_chat_span_async() {
    has_only_the_run(false).await;
}

#[tokio::test]
async fn auto_wire_chat_client_streaming_disabled_does_not_emit_chat_span_async() {
    has_only_the_run(true).await;
}
