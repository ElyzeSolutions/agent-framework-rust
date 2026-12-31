//! Which spans and events go to `OpenTelemetry`.

use agent_framework_core::telemetry::SPAN_EVENTS;
use tracing::{Level, Metadata};

/// The crates that carry requests, also the ones of the telemetry. Their own spans would make new telemetry with each export, without an
/// end. The span of an MCP connection of `rmcp` lasts as long as the connection.
const CARRIERS: &[&str] = &[
    "h2",
    "hyper",
    "hyper_util",
    "opentelemetry",
    "opentelemetry_http",
    "opentelemetry_otlp",
    "opentelemetry_sdk",
    "reqwest",
    "rmcp",
    "rustls",
    "tonic",
    "tower",
];

/// The start of the target of everything that the framework tells.
const FRAMEWORK: &str = "agent_framework";

/// A log line of the framework from the level "info" up. An event of a span is no log line, and the text of an error on it neither.
#[must_use]
pub fn is_framework_line(metadata: &Metadata<'_>) -> bool {
    metadata.is_event()
        && metadata.target().starts_with(FRAMEWORK)
        && *metadata.level() <= Level::INFO
        && !is_span_event(metadata)
}

/// Spans of the program and of the framework, and what belongs on them. A log line of the framework does not: it would mark the span as
/// failed when its level is "error".
pub(crate) fn belongs_to_spans(metadata: &Metadata<'_>) -> bool {
    let target = metadata.target();
    let source = target.split("::").next().unwrap_or(target);
    if *metadata.level() > Level::INFO || CARRIERS.contains(&source) {
        return false;
    }
    metadata.is_span() || !target.starts_with(FRAMEWORK) || is_span_event(metadata)
}

fn is_span_event(metadata: &Metadata<'_>) -> bool {
    metadata.target() == SPAN_EVENTS || metadata.fields().field("exception.type").is_some()
}
