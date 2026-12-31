//! `core/tests/core/test_observability.py`: what needs `OpenTelemetry` itself.

use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::telemetry::{MessageEvent, Telemetry};
use agent_framework_opentelemetry::{OpenTelemetrySink, layer, scope};
use opentelemetry::logs::AnyValue;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry::trace::{Span as _, Tracer as _, TracerProvider as _};
use opentelemetry::{InstrumentationScope, Key, KeyValue};
use opentelemetry_sdk::logs::{InMemoryLogExporter, SdkLoggerProvider};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, SdkMeterProvider};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use serde_json::json;
use tracing_subscriber::layer::SubscriberExt as _;

#[test]
fn test_capture_messages_exports_native_otel_event() {
    let spans = InMemorySpanExporter::default();
    let traces = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    let exported = InMemoryLogExporter::default();
    let logs = SdkLoggerProvider::builder()
        .with_simple_exporter(exported.clone())
        .build();
    let telemetry = Telemetry::new(&Settings::default()).unwrap();
    telemetry.set_sink(Arc::new(OpenTelemetrySink::new().with_logs(&logs)));

    let subscriber = tracing_subscriber::registry().with(layer(&traces));
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(5);
    tracing::subscriber::with_default(subscriber, || {
        tracing::info_span!("test_span").in_scope(|| {
            let body = json!({"content": "Test"});
            let event = MessageEvent::new("gen_ai.user.message", "test_provider", body, time);
            telemetry.sink().send(event);
        });
    });

    let span = spans.get_finished_spans().unwrap().remove(0);
    let logs = exported.get_emitted_logs().unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].instrumentation.name(), "agent_framework");
    let record = &logs[0].record;
    assert_eq!(record.event_name(), Some("gen_ai.user.message"));
    assert_eq!(record.timestamp(), Some(time));
    let body: AnyValue = [("content", "Test")].into_iter().collect();
    assert_eq!(record.body(), Some(&body));
    let attributes: Vec<_> = record.attributes_iter().cloned().collect();
    let system = Key::from_static_str("gen_ai.system");
    assert_eq!(attributes, [(system, AnyValue::from("test_provider"))]);
    let context = record.trace_context().unwrap();
    assert_eq!(context.trace_id, span.span_context.trace_id());
    assert_eq!(context.span_id, span.span_context.span_id());
}

fn other_scope(name: &'static str, version: &'static str) -> InstrumentationScope {
    let attribute = KeyValue::new("custom", "attribute");
    let scope = InstrumentationScope::builder(name).with_version(version);
    scope.with_attributes([attribute]).build()
}

#[test]
fn test_get_meter() {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    for scope in [scope(), other_scope("custom_meter", "1.0.0")] {
        let meter = provider.meter_with_scope(scope);
        meter.u64_counter("requests").build().add(1, &[]);
    }
    provider.force_flush().unwrap();
    let metrics = exporter.get_finished_metrics().unwrap();
    let mut names: Vec<_> = metrics[0]
        .scope_metrics()
        .map(|metrics| (metrics.scope().name(), metrics.scope().version()))
        .collect();
    names.sort_unstable();
    let version = Some(env!("CARGO_PKG_VERSION"));
    let expected = [
        ("agent_framework", version),
        ("custom_meter", Some("1.0.0")),
    ];
    assert_eq!(names, expected);
}

#[test]
fn test_get_tracer() {
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    for scope in [scope(), other_scope("custom_module", "2.0.0")] {
        provider
            .tracer_with_scope(scope)
            .start("my_operation")
            .end();
    }
    let spans = exporter.get_finished_spans().unwrap();
    let names: Vec<_> = spans
        .iter()
        .map(|span| {
            (
                span.instrumentation_scope.name(),
                span.instrumentation_scope.version(),
            )
        })
        .collect();
    let version = Some(env!("CARGO_PKG_VERSION"));
    let expected = [
        ("agent_framework", version),
        ("custom_module", Some("2.0.0")),
    ];
    assert_eq!(names, expected);
}
