//! What the exporters get.

use agent_framework_core::telemetry::Telemetry;
use agent_framework_exporters::{Exporters, Setup, only_framework};
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry::{Key, KeyValue};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::InMemoryLogExporter;
use opentelemetry_sdk::metrics::InMemoryMetricExporter;
use opentelemetry_sdk::metrics::data::{ResourceMetrics, ScopeMetrics};
use opentelemetry_sdk::trace::InMemorySpanExporter;
use tracing_subscriber::layer::SubscriberExt as _;

use super::settings;

fn start(setup: Setup) -> Exporters {
    setup
        .start(&Telemetry::new(&settings(&[])).unwrap())
        .unwrap()
}

/// The names of the counters that go out.
async fn counted(setup: Setup) -> Vec<String> {
    let metrics = InMemoryMetricExporter::default();
    let exporters = start(setup.metric_exporter(metrics.clone()));
    let meter = exporters.metrics().unwrap().meter("test");
    for name in ["agent_framework.a", "gen_ai.b", "http.c"] {
        meter.u64_counter(name).build().add(1, &[]);
    }
    exporters.flush().await.unwrap();
    let finished = metrics.get_finished_metrics().unwrap();
    let scopes = finished.iter().flat_map(ResourceMetrics::scope_metrics);
    let metrics = scopes.flat_map(ScopeMetrics::metrics);
    let mut names: Vec<_> = metrics.map(|metric| metric.name().to_owned()).collect();
    names.sort_unstable();
    names
}

#[tokio::test]
async fn test_create_metric_views() {
    let names = counted(Setup::new().view(only_framework)).await;
    assert_eq!(names, ["agent_framework.a", "gen_ai.b"]);
}

#[tokio::test]
async fn test_configure_otel_providers_with_views() {
    use opentelemetry_sdk::metrics::{Aggregation, Stream};
    let nothing = Setup::new().view(|_| {
        let dropped = Stream::builder().with_aggregation(Aggregation::Drop);
        dropped.build().ok()
    });
    assert_eq!(counted(nothing).await.len(), 0);
}

#[tokio::test]
async fn test_configure_otel_providers_without_views() {
    let names = counted(Setup::new()).await;
    assert_eq!(names, ["agent_framework.a", "gen_ai.b", "http.c"]);
}

#[tokio::test]
async fn test_configure_providers_share_agent_framework_resource() {
    let spans = InMemorySpanExporter::default();
    let logs = InMemoryLogExporter::default();
    let metrics = InMemoryMetricExporter::default();
    let exporters = start(
        Setup::new()
            .service_name("foundry-test")
            .resource_attributes([KeyValue::new("deployment.environment", "test")])
            .span_exporter(ResourceOf::new(spans.clone()))
            .log_exporter(logs.clone())
            .metric_exporter(metrics.clone()),
    );
    let subscriber = tracing_subscriber::registry().with(exporters.layer());
    tracing::subscriber::with_default(subscriber, || {
        tracing::info_span!("test").in_scope(|| {
            tracing::warn!(target: "agent_framework", "test log");
            tracing::warn!("a line of the program");
        });
    });
    let meter = exporters.metrics().unwrap().meter("test");
    meter.u64_counter("test_counter").build().add(1, &[]);
    exporters.flush().await.unwrap();

    let logs = logs.get_emitted_logs().unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].record.body(), Some(&"test log".into()));
    let span = spans.get_finished_spans().unwrap().remove(0);
    // The line belongs to the span in which it was written.
    let context = logs[0].record.trace_context().unwrap();
    assert_eq!(context.span_id, span.span_context.span_id());
    let finished = metrics.get_finished_metrics().unwrap();
    let resources = [
        logs[0].resource.clone().into_owned(),
        finished[0].resource().clone(),
        ResourceOf::last(),
    ];
    for resource in resources {
        let text = |name| {
            resource
                .get(&Key::from_static_str(name))
                .unwrap()
                .to_string()
        };
        assert_eq!(text("microsoft.agent-framework"), "True");
        assert_eq!(text("service.name"), "foundry-test");
        assert_eq!(text("deployment.environment"), "test");
    }
}

/// The exporter in memory does not keep the resource of the spans, so this one remembers it.
#[derive(Debug)]
struct ResourceOf(InMemorySpanExporter);

static SEEN: std::sync::Mutex<Option<Resource>> = std::sync::Mutex::new(None);

impl ResourceOf {
    fn new(exporter: InMemorySpanExporter) -> Self {
        Self(exporter)
    }

    fn last() -> Resource {
        SEEN.lock().unwrap().clone().unwrap()
    }
}

impl opentelemetry_sdk::trace::SpanExporter for ResourceOf {
    fn export(
        &self,
        batch: Vec<opentelemetry_sdk::trace::SpanData>,
    ) -> impl Future<Output = opentelemetry_sdk::error::OTelSdkResult> + Send {
        self.0.export(batch)
    }

    fn set_resource(&mut self, resource: &Resource) {
        *SEEN.lock().unwrap() = Some(resource.clone());
    }
}

#[tokio::test]
async fn test_configure_providers_with_span_exporters() {
    let exporters = start(Setup::new().span_exporter(InMemorySpanExporter::default()));
    assert!(exporters.traces().is_some());
    assert!(exporters.metrics().is_none());
    assert!(exporters.logs().is_none());
}
