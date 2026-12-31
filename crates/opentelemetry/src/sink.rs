//! Measurements and messages.

use agent_framework_core::telemetry::metrics::METRICS;
use agent_framework_core::telemetry::{
    Amount, AttributeValue, MessageEvent, Metric, MetricAttributes, TelemetrySink, TraceContext,
    names,
};
use opentelemetry::logs::{LogRecord as _, Logger, LoggerProvider};
use opentelemetry::metrics::{Histogram, Meter, MeterProvider};
use opentelemetry::trace::{
    SpanContext, SpanId, TraceContextExt as _, TraceFlags, TraceId, TraceState,
};
use opentelemetry::{KeyValue, Value};
use tracing::Span;
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

use crate::{body, scope};

/// Takes the measurements and the messages of the framework. Without a provider for one of them, that one goes nowhere.
#[derive(Default)]
pub struct OpenTelemetrySink {
    metrics: Vec<(&'static str, Instrument)>,
    send: Option<Box<dyn Fn(MessageEvent) + Send + Sync>>,
}

impl OpenTelemetrySink {
    /// A sink that takes nothing yet. It knows whether a span is recorded.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Measures with this provider.
    #[must_use]
    pub fn with_metrics(mut self, provider: &(impl MeterProvider + ?Sized)) -> Self {
        let meter = provider.meter_with_scope(scope());
        let instruments = METRICS.iter();
        self.metrics = instruments
            .map(|metric| (metric.name, Instrument::new(&meter, metric)))
            .collect();
        self
    }

    /// Sends each message as an event with a name and an object to this provider.
    #[must_use]
    pub fn with_logs<P>(mut self, provider: &P) -> Self
    where
        P: LoggerProvider,
        P::Logger: Send + Sync + 'static,
    {
        let logger = provider.logger_with_scope(scope());
        self.send = Some(Box::new(move |event| {
            let mut record = logger.create_log_record();
            record.set_event_name(event.name);
            record.set_timestamp(event.time);
            record.add_attribute(names::SYSTEM, event.provider);
            record.set_body(body::of(event.body));
            // The SDK adds the ids of the span that is active now.
            logger.emit(record);
        }));
        self
    }
}

impl TelemetrySink for OpenTelemetrySink {
    fn measure(&self, metric: &Metric, amount: Amount, attributes: &MetricAttributes) {
        let instrument = self.metrics.iter().find(|(name, _)| *name == metric.name);
        let Some((_, instrument)) = instrument else {
            return;
        };
        let attributes: Vec<_> = attributes
            .iter()
            .map(|(name, value)| KeyValue::new(*name, attribute(value)))
            .collect();
        match (instrument, amount) {
            (Instrument::Seconds(histogram), Amount::Seconds(seconds)) => {
                histogram.record(seconds, &attributes);
            }
            (Instrument::Tokens(histogram), Amount::Tokens(tokens)) => {
                histogram.record(tokens, &attributes);
            }
            _ => {}
        }
    }

    fn is_measuring(&self) -> bool {
        !self.metrics.is_empty()
    }

    fn send(&self, event: MessageEvent) {
        if let Some(send) = &self.send {
            send(event);
        }
    }

    fn is_recording(&self, span: &Span) -> bool {
        let context = span.context();
        let known = context.span();
        if known.span_context().is_valid() {
            known.is_recording()
        } else {
            // The spans go to another place than `OpenTelemetry`.
            !span.is_disabled()
        }
    }

    fn rename(&self, span: &Span, name: &str) {
        span.record("otel.name", name);
        span.context().span().update_name(name.to_owned());
    }

    fn trace_context(&self, span: &Span) -> Option<TraceContext> {
        let context = span.context();
        let known = context.span();
        let place = known.span_context();
        (place.is_valid() && known.is_recording()).then(|| {
            let trace = u128::from_be_bytes(place.trace_id().to_bytes());
            let span = u64::from_be_bytes(place.span_id().to_bytes());
            TraceContext::new(trace, span, place.is_sampled())
        })
    }

    fn link(&self, span: &Span, earlier: &TraceContext) {
        let Some((trace, id, sampled)) = earlier.ids() else {
            return;
        };
        let flags = TraceFlags::default().with_sampled(sampled);
        let (trace, id) = (TraceId::from(trace), SpanId::from(id));
        // The message can come from another process.
        let place = SpanContext::new(trace, id, flags, true, TraceState::default());
        span.add_link(place);
    }
}

enum Instrument {
    Seconds(Histogram<f64>),
    Tokens(Histogram<u64>),
}

impl Instrument {
    fn new(meter: &Meter, metric: &Metric) -> Self {
        if metric.unit == "tokens" {
            let histogram = meter.u64_histogram(metric.name);
            Self::Tokens(
                histogram
                    .with_unit(metric.unit)
                    .with_description(metric.description)
                    .with_boundaries(metric.limits.to_vec())
                    .build(),
            )
        } else {
            let histogram = meter.f64_histogram(metric.name);
            Self::Seconds(
                histogram
                    .with_unit(metric.unit)
                    .with_description(metric.description)
                    .with_boundaries(metric.limits.to_vec())
                    .build(),
            )
        }
    }
}

fn attribute(value: &AttributeValue) -> Value {
    match value {
        AttributeValue::Text(text) => Value::from(text.clone()),
        AttributeValue::Number(number) => Value::I64(*number),
    }
}
