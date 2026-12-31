//! The ways in which a run ends without an answer.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentExt as _, AgentStream};
use agent_framework_testkit::SpanRecord;

use super::agents::{only_span, read};
use super::small_agent::{SmallAgent, parts};
use super::{Probe, SENSITIVE};

const SECRET: &str = "founder-secret-token";

fn failure() -> Error {
    Error::new(ErrorKind::Agent, format!("Agent failed: {SECRET}"))
}

fn failing() -> SmallAgent {
    SmallAgent::with(|_| AgentStream::from_error(failure()))
}

fn is_failed(span: &SpanRecord) {
    assert!(span.is_error());
    assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("Agent"));
}

#[tokio::test]
async fn test_agent_observability_with_exception() {
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let probe = Probe::new(switches);
        let run = failing()
            .run("Hello")
            .value(probe.telemetry.clone())
            .into_future();
        assert!(run.await.unwrap_err().to_string().contains("Agent failed"));
        let span = only_span(&probe);
        is_failed(&span);
        let description = span.get("otel.status_description");
        assert_eq!(
            description.is_some_and(|text| text.contains(SECRET)),
            is_sensitive
        );
        // Not in the span, not in a log line, not in a measurement.
        assert_eq!(probe.recording.everything().contains(SECRET), is_sensitive);
    }
}

#[tokio::test]
async fn test_agent_streaming_exception() {
    let probe = Probe::new(SENSITIVE);
    let agent = SmallAgent::with(|_| parts(["Starting"], Some(failure())));
    let stream = agent.run("Hello").value(probe.telemetry.clone()).stream();
    let (texts, answer) = read(stream).await;
    assert_eq!(texts, ["Starting"]);
    assert!(answer.unwrap_err().to_string().contains("Agent failed"));
    // Python can lose this span. Here it always ends.
    is_failed(&only_span(&probe));
}

/// Rust has no variables of a context that somebody must put back. What stays is the end of the span.
#[tokio::test]
async fn test_agent_streaming_execute_failure_closes_span_and_resets_contextvars() {
    let probe = Probe::new(&[]);
    let stream = failing()
        .run("Hello")
        .value(probe.telemetry.clone())
        .stream();
    let (texts, answer) = read(stream).await;
    assert_eq!(texts, <[&str; 0]>::default());
    answer.unwrap_err();
    is_failed(&only_span(&probe));
}

#[tokio::test]
async fn test_agent_run_error_path_contextvars_safe_when_awaited_in_different_context() {
    let probe = Probe::new(SENSITIVE);
    let run = failing()
        .run("Hello")
        .value(probe.telemetry.clone())
        .into_future();
    let error = tokio::spawn(run).await.unwrap().unwrap_err();
    assert!(error.to_string().contains("Agent failed"));
    is_failed(&only_span(&probe));
}
