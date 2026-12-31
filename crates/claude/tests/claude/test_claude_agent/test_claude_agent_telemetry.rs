use agent_framework_claude::ClaudeAgent;
use agent_framework_core::AgentExt;
use agent_framework_core::types::{AgentResponse, ErrorKind, Result};
use agent_framework_testkit::{Recorder, SpanRecord, in_time};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::fake::{FakeClaude, result, turn};

fn usual() -> FakeClaude {
    FakeClaude::saying(turn("Hello!", "session-123"))
}

fn named(fake: &FakeClaude, name: &str) -> ClaudeAgent {
    fake.builder().name(name).build().unwrap()
}

/// One run with the telemetry on or off, and its spans.
async fn recorded(agent: &ClaudeAgent, is_on: &str) -> (Result<AgentResponse>, Vec<SpanRecord>) {
    let recording = Recorder::start();
    let settings = [("ENABLE_INSTRUMENTATION", is_on)];
    let telemetry = recording.telemetry(&settings).unwrap();
    let answer = in_time(agent.run("Hello").value(telemetry)).await;
    (answer, recording.spans())
}

#[tokio::test]
async fn test_run_emits_span_when_instrumentation_enabled() {
    let agent = named(&usual(), "test-agent");
    let (answer, spans) = recorded(&agent, "true").await;
    assert_eq!(answer.unwrap().text(), "Hello!");
    assert_eq!(spans.len(), 1);
    let field = |name: &str| spans[0].get(name).unwrap();
    assert_eq!(field("gen_ai.agent.name"), "test-agent");
    assert_eq!(field("gen_ai.operation.name"), "invoke_agent");
}

#[tokio::test]
async fn test_run_skips_telemetry_when_instrumentation_disabled() {
    let agent = named(&usual(), "test-agent");
    let (answer, spans) = recorded(&agent, "false").await;
    assert_eq!(answer.unwrap().text(), "Hello!");
    assert_eq!(spans.len(), 0);
}

#[tokio::test]
async fn test_run_stream_emits_span_when_instrumentation_enabled() {
    let agent = named(&usual(), "stream-agent");
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[]).unwrap();
    let mut stream = agent.run("Hello").value(telemetry).stream();
    assert_eq!(recording.spans().len(), 0, "nobody reads the stream yet");
    let mut texts = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        let text = update.unwrap().text();
        if !text.is_empty() {
            texts.push(text);
        }
    }
    drop(stream);
    assert_eq!(texts, ["Hello!"]);
    let spans = recording.spans();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].name, "invoke_agent stream-agent");
    assert!(spans[0].is_closed);
}

#[tokio::test]
async fn test_run_captures_exception_in_span() {
    let more = json!({ "subtype": "error", "is_error": true, "result": "Model not found" });
    let agent = named(
        &FakeClaude::saying([result("error-session", &more)]),
        "error-agent",
    );
    let (answer, spans) = recorded(&agent, "true").await;
    let error = answer.unwrap_err();
    assert_eq!(spans.len(), 1);
    assert!(spans[0].is_error());
    assert!(spans[0].is_closed);
    assert_eq!(error.kind(), ErrorKind::Agent);
    assert_eq!(spans[0].get("error.type").as_deref(), Some("Agent"));
    // The text of an error can hold private data, so it needs its own switch.
    assert_eq!(spans[0].get("otel.status_description"), None);
}

#[tokio::test]
async fn test_telemetry_uses_correct_provider_name() {
    let agent = named(&usual(), "test-agent");
    let (_, spans) = recorded(&agent, "true").await;
    let provider = spans[0].get("gen_ai.provider.name");
    assert_eq!(provider.as_deref(), Some("anthropic.claude"));
}
