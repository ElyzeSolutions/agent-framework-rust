//! Shortcuts for tests that read spans.

use agent_framework_core::telemetry::{Telemetry, TraceContext};
use agent_framework_testkit::{Recorder, SpanRecord};
use agent_framework_workflows::{RunnerContext, WorkflowMessage};

/// The secret in the texts of errors.
pub const SECRET: &str = "founder-secret-token";

/// The switches of a test. Spans, and what is measured, come to its recorder.
pub fn telemetry(recorder: &Recorder, sensitive: bool) -> Telemetry {
    let sensitive = sensitive.to_string();
    let variables = [("ENABLE_SENSITIVE_DATA", sensitive.as_str())];
    recorder.telemetry(&variables).unwrap()
}

/// A context without a workflow.
pub fn context(recorder: &Recorder) -> RunnerContext {
    RunnerContext::new().value(telemetry(recorder, false))
}

/// A span of another process.
pub fn foreign(span: u64) -> TraceContext {
    TraceContext::new(0x4bf9_2f35_77b3_4da6_a3ce_929d_0e0e_4736, span, true)
}

/// A message that these spans sent.
pub fn sent_by(mut message: WorkflowMessage, spans: &[u64]) -> WorkflowMessage {
    message.trace_contexts = spans.iter().copied().map(foreign).collect();
    message
}

/// The names of the events on a span.
pub fn events(recorder: &Recorder, span: &SpanRecord) -> Vec<String> {
    let lines = recorder.lines().into_iter();
    let on_span = lines.filter(|line| line.target == "agent_framework::span" && line.is_in(span));
    on_span.map(|line| line.message).collect()
}

/// The value of an event on a span.
pub fn event_value(recorder: &Recorder, name: &str, field: &str) -> Option<String> {
    let mut lines = recorder.lines().into_iter();
    let line = lines.find(|line| line.message == name)?;
    Some(line.fields.get(field)?.as_str()?.to_owned())
}

/// The span failed with this kind of error. Only with the switch for private data it has the secret.
#[track_caller]
pub fn assert_failed(recorder: &Recorder, span: &SpanRecord, kind: &str, sensitive: bool) {
    assert!(span.is_error());
    assert_eq!(span.get("error.type").as_deref(), Some(kind));
    let status = span.get("otel.status_description").unwrap_or_default();
    assert_eq!(status.contains(SECRET), sensitive);
    let lines = recorder.lines().into_iter();
    let mut texts =
        lines.filter(|line| line.is_in(span) && line.fields.contains_key("exception.type"));
    let text = texts
        .next()
        .map(|line| line.fields["exception.message"].to_string());
    assert_eq!(text.is_some(), sensitive);
    assert_eq!(text.is_some_and(|text| text.contains(SECRET)), sensitive);
}
