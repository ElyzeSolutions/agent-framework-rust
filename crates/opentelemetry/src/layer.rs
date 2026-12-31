//! Spans of `tracing` as spans of `OpenTelemetry`.

use opentelemetry::trace::{Tracer, TracerProvider};
use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::registry::LookupSpan;

use crate::filter::belongs_to_spans;
use crate::scope;

/// Makes a span of `OpenTelemetry` from each span of the program and of the framework, from the level "info" up.
///
/// The attributes are only the ones of the conventions: no line of code, no thread, no target. Spans of the crates that send telemetry are
/// left out.
///
/// Use one such layer for a subscriber. A program that has its own layer of `tracing-opentelemetry` needs only the
/// [`OpenTelemetrySink`](crate::OpenTelemetrySink).
pub fn layer<S, P>(provider: &P) -> impl Layer<S> + Send + Sync + use<S, P>
where
    S: Subscriber + for<'span> LookupSpan<'span> + Send + Sync,
    P: TracerProvider,
    P::Tracer: Tracer + Send + Sync + 'static,
    <P::Tracer as Tracer>::Span: Send + Sync,
{
    tracing_opentelemetry::layer()
        .with_tracer(provider.tracer_with_scope(scope()))
        .with_location(false)
        .with_threads(false)
        .with_target(false)
        .with_level(false)
        .with_tracked_inactivity(false)
        .with_filter(filter_fn(belongs_to_spans).with_max_level_hint(LevelFilter::INFO))
}
