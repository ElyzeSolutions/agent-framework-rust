//! What a store of `OpenTelemetry` gets from a request to a model. The names in the tests of the other crates come from `tracing`.
#![cfg(test)]

mod retention;
mod workflows;

use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Message};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Environment, Settings};
use agent_framework_opentelemetry::{OpenTelemetrySink, layer};
use agent_framework_telemetry::ObservedClient;
use agent_framework_testkit::{FakeClient, Reply};
use opentelemetry::trace::{SpanKind, Status};
use opentelemetry::{Key, Value};
use opentelemetry_sdk::logs::{InMemoryLogExporter, SdkLoggerProvider};
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, HistogramDataPoint, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, SdkMeterProvider};
use opentelemetry_sdk::trace::{InMemorySpanExporter, Sampler, SdkTracerProvider, SpanData};
use tracing_subscriber::layer::SubscriberExt as _;

struct Store {
    spans: InMemorySpanExporter,
    traces: SdkTracerProvider,
    metrics: InMemoryMetricExporter,
    meters: SdkMeterProvider,
    logs: InMemoryLogExporter,
    telemetry: Telemetry,
    _guard: tracing::subscriber::DefaultGuard,
}

impl Store {
    fn new(sampler: Sampler, sensitive: bool) -> Self {
        let spans = InMemorySpanExporter::default();
        let traces = SdkTracerProvider::builder()
            .with_sampler(sampler)
            .with_simple_exporter(spans.clone())
            .build();
        let metrics = InMemoryMetricExporter::default();
        let meters = SdkMeterProvider::builder()
            .with_periodic_exporter(metrics.clone())
            .build();
        let logs = InMemoryLogExporter::default();
        let loggers = SdkLoggerProvider::builder()
            .with_simple_exporter(logs.clone())
            .build();
        let environment = Environment::empty().with("ENABLE_SENSITIVE_DATA", sensitive.to_string());
        let settings = Settings::default().with_environment(environment);
        let telemetry = Telemetry::new(&settings).unwrap();
        let sink = OpenTelemetrySink::new()
            .with_metrics(&meters)
            .with_logs(&loggers);
        telemetry.set_sink(Arc::new(sink));
        let subscriber = tracing_subscriber::registry().with(layer(&traces));
        let guard = tracing::subscriber::set_default(subscriber);
        Self {
            spans,
            traces,
            metrics,
            meters,
            logs,
            telemetry,
            _guard: guard,
        }
    }

    async fn ask(&self, reply: impl Into<Reply>) {
        let client = ObservedClient::new(FakeClient::new([reply.into()]));
        let messages = vec![Message::user("my secret question")];
        let mut request = ChatRequest::new(messages, ChatOptions::default());
        request.call.values = request.call.values.with(self.telemetry.clone());
        let _answer = client.respond(request).finish().await;
    }

    fn spans(&self) -> Vec<SpanData> {
        self.traces.force_flush().unwrap();
        self.spans.get_finished_spans().unwrap()
    }

    /// The name, the unit, the limits and the sum of each histogram.
    fn histograms(&self) -> Vec<(String, String, usize, f64)> {
        self.meters.force_flush().unwrap();
        let mut found = Vec::new();
        for resource in self.metrics.get_finished_metrics().unwrap() {
            for metric in resource.scope_metrics().flat_map(|scope| {
                assert_eq!(scope.scope().name(), "agent_framework");
                scope.metrics()
            }) {
                let (limits, sum) = match metric.data() {
                    AggregatedMetrics::F64(MetricData::Histogram(data)) => {
                        let point = data.data_points().next().unwrap();
                        (point.bounds().count(), point.sum())
                    }
                    AggregatedMetrics::U64(MetricData::Histogram(data)) => {
                        let point = data.data_points().next().unwrap();
                        let sum = data.data_points().map(HistogramDataPoint::sum).sum::<u64>();
                        (
                            point.bounds().count(),
                            f64::from(u32::try_from(sum).unwrap()),
                        )
                    }
                    _ => panic!("{} is no histogram", metric.name()),
                };
                let name = metric.name().to_owned();
                found.push((name, metric.unit().to_owned(), limits, sum));
            }
        }
        found.sort_by(|left, right| left.0.cmp(&right.0));
        found
    }
}

fn attribute(span: &SpanData, name: &'static str) -> Option<Value> {
    let name = Key::from_static_str(name);
    let found = span
        .attributes
        .iter()
        .rfind(|attribute| attribute.key == name);
    found.map(|attribute| attribute.value.clone())
}

fn answer() -> ChatResponse {
    let answer = serde_json::json!({
        "messages": [{"role": "assistant", "contents": [{"type": "text", "text": "my secret answer"}]}],
        "response_id": "r1", "model": "real-model", "finish_reason": "stop",
        "usage_details": {"input_token_count": 30, "output_token_count": 12},
    });
    serde_json::from_value(answer).unwrap()
}

#[tokio::test]
async fn a_request_is_one_span_with_typed_attributes() {
    let store = Store::new(Sampler::AlwaysOn, false);
    store.ask(answer()).await;
    let spans = store.spans();
    assert_eq!(spans.len(), 1);
    let span = &spans[0];
    // The client did not know its model, and the layer read the name when the span started.
    assert_eq!(span.name, "chat real-model");
    assert_eq!(span.span_kind, SpanKind::Internal);
    assert_eq!(span.status, Status::Unset);
    assert_eq!(
        attribute(span, "gen_ai.request.model"),
        Some("real-model".into())
    );
    assert_eq!(
        attribute(span, "gen_ai.usage.input_tokens"),
        Some(Value::I64(30))
    );
    assert_eq!(attribute(span, "gen_ai.response.id"), Some("r1".into()));
    for name in [
        "code.file.path",
        "thread.id",
        "target",
        "level",
        "busy_ns",
        "otel.name",
    ] {
        assert_eq!(attribute(span, name), None, "{name}");
    }
    assert_eq!(store.logs.get_emitted_logs().unwrap().len(), 0);
    let seen = format!("{spans:?}");
    assert!(!seen.contains("my secret"), "{seen}");
}

#[tokio::test]
async fn messages_are_events_of_the_span_when_the_program_allows_it() {
    let store = Store::new(Sampler::AlwaysOn, true);
    store.ask(answer()).await;
    let span = store.spans().remove(0);
    let input = attribute(&span, "gen_ai.input.messages").unwrap();
    assert!(input.as_str().contains("my secret question"));
    let logs = store.logs.get_emitted_logs().unwrap();
    let names: Vec<_> = logs.iter().map(|log| log.record.event_name()).collect();
    assert_eq!(names, [Some("gen_ai.user.message"), Some("gen_ai.choice")]);
    for log in &logs {
        let context = log.record.trace_context().unwrap();
        assert_eq!(context.span_id, span.span_context.span_id());
    }
}

#[tokio::test]
async fn a_failed_request_shows_its_error_only_when_the_program_allows_it() {
    for sensitive in [false, true] {
        let store = Store::new(Sampler::AlwaysOn, sensitive);
        let error = Error::new(ErrorKind::ChatClient, "my secret error");
        store.ask(error).await;
        let span = store.spans().remove(0);
        assert_eq!(attribute(&span, "error.type"), Some("ChatClient".into()));
        let Status::Error { description } = &span.status else {
            panic!("{:?}", span.status)
        };
        assert_eq!(description.contains("my secret error"), sensitive);
        let events: Vec<_> = span.events.iter().map(|event| &*event.name).collect();
        assert_eq!(events.len(), usize::from(sensitive));
        assert!(events.iter().all(|name| *name == "exception"), "{events:?}");
        assert_eq!(format!("{span:?}").contains("my secret"), sensitive);
    }
}

#[tokio::test]
async fn measurements_have_units_and_limits_and_do_not_depend_on_the_sampler() {
    let store = Store::new(Sampler::AlwaysOff, true);
    store.ask(answer()).await;
    assert_eq!(store.spans().len(), 0);
    let histograms = store.histograms();
    let known: Vec<_> = histograms
        .iter()
        .map(|(name, unit, limits, _)| (name.as_str(), unit.as_str(), *limits))
        .collect();
    let expected = [
        ("gen_ai.client.operation.duration", "s", 14),
        ("gen_ai.client.operation.time_to_first_chunk", "s", 14),
        ("gen_ai.client.token.usage", "tokens", 14),
    ];
    assert_eq!(known, expected);
    assert!((histograms[2].3 - 42.0).abs() < 0.1);
}

#[tokio::test]
async fn a_log_line_of_the_framework_does_not_change_a_span() {
    let store = Store::new(Sampler::AlwaysOn, false);
    tracing::info_span!("work of the program").in_scope(|| {
        tracing::error!(target: "agent_framework_engine", error = "a detail", "a line");
        tracing::info!(target: "h2::client", "a line of a carrier");
        tracing::info_span!(target: "hyper::proto", "a request of a carrier").in_scope(|| ());
        tracing::info!("a line of the program");
    });
    let spans = store.spans();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].status, Status::Unset);
    let events: Vec<_> = spans[0].events.iter().map(|event| &*event.name).collect();
    assert_eq!(events, ["a line of the program"]);
}
