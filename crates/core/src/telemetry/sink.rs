//! Where measurements and messages go. Spans go to `tracing`.

use std::time::SystemTime;

use serde_json::Value;
use tracing::Span;

use super::{Amount, Metric, MetricAttributes, TraceContext};

/// The target of an event that belongs to its span, for example `workflow.started`. All other events of the framework are log lines.
pub const SPAN_EVENTS: &str = "agent_framework::span";

/// One message of a conversation as an event of the baseline conventions.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MessageEvent {
    /// The name, for example `gen_ai.user.message`.
    pub name: &'static str,
    /// The provider of the model. It is the attribute `gen_ai.system` in both versions of the conventions.
    pub provider: String,
    /// The message. It is an object.
    pub body: Value,
    /// The time. Events of one request have rising times, so an exporter that sorts keeps their order.
    pub time: SystemTime,
}

impl MessageEvent {
    /// An event with these parts.
    pub fn new(
        name: &'static str,
        provider: impl Into<String>,
        body: Value,
        time: SystemTime,
    ) -> Self {
        Self {
            name,
            provider: provider.into(),
            body,
            time,
        }
    }
}

/// Takes what `tracing` cannot carry: measurements, and events with an object. The crate
/// `agent-framework-rust-opentelemetry` has one for `OpenTelemetry`.
///
/// The calls come from the task that does the work, inside the span that they belong to. So they must be quick, and must not panic.
pub trait TelemetrySink: Send + Sync {
    /// Keeps a measured value.
    fn measure(&self, metric: &Metric, amount: Amount, attributes: &MetricAttributes);

    /// Tells whether somebody wants the measurements. If not, the framework does not prepare them.
    fn is_measuring(&self) -> bool {
        true
    }

    /// Sends a message. It comes only when the program allows private data.
    fn send(&self, event: MessageEvent);

    /// Tells whether somebody reads this span. If not, the framework does not write the messages of the conversation into it.
    fn is_recording(&self, span: &Span) -> bool {
        !span.is_disabled()
    }

    /// Gives a span another name. The model of a request can be known only when the answer is there.
    ///
    /// The layer between `tracing` and `OpenTelemetry` does not read the field `otel.name` again after the span started, so a sink for
    /// `OpenTelemetry` must change the name there.
    fn rename(&self, span: &Span, name: &str) {
        span.record("otel.name", name);
    }

    /// Where a span is in its trace, for a link from a later span. `None` when nobody keeps the span.
    ///
    /// `tracing` has no such numbers, so only a sink for `OpenTelemetry` knows them.
    fn trace_context(&self, _span: &Span) -> Option<TraceContext> {
        None
    }

    /// Links a new span to an earlier one. The place can come from a file, so a wrong one must do nothing.
    fn link(&self, _span: &Span, _earlier: &TraceContext) {}
}

/// Used when the program has no sink: events go to `tracing`, and measurements go nowhere.
pub(super) struct Plain;

impl TelemetrySink for Plain {
    fn measure(&self, _metric: &Metric, _amount: Amount, _attributes: &MetricAttributes) {}

    fn is_measuring(&self) -> bool {
        false
    }

    fn send(&self, event: MessageEvent) {
        let MessageEvent {
            name,
            provider,
            body,
            ..
        } = event;
        // Safe in a log: nobody sends a message with its `body` when the switch for private data is off. `provider` is a name.
        tracing::info!(event.name = name, gen_ai.system = provider, %body, "{name}");
    }
}
