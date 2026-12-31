//! What the framework gives to `OpenTelemetry`: spans, measurements and events, in the form of the Python runner.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{Environment, Settings};
use agent_framework_opentelemetry::{OpenTelemetrySink, layer};
use opentelemetry::logs::AnyValue;
use opentelemetry::trace::{SpanId, SpanKind, Status};
use opentelemetry::{Array, KeyValue, Value as Attribute};
use opentelemetry_sdk::logs::{InMemoryLogExporter, SdkLogRecord, SdkLoggerProvider};
use opentelemetry_sdk::metrics::data::{
    AggregatedMetrics, HistogramDataPoint, Metric, MetricData, ResourceMetrics,
};
use opentelemetry_sdk::metrics::{
    InMemoryMetricExporter, InMemoryMetricExporterBuilder, SdkMeterProvider, Temporality,
};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
use serde_json::{Map, Value, json};
use tracing::subscriber::DefaultGuard;
use tracing_subscriber::layer::SubscriberExt as _;

use crate::Failure;

/// The stores of one scenario. The spans of this thread go into them as long as this value lives.
pub(crate) struct Observed {
    /// The runs of the scenario get it as a value.
    pub(crate) telemetry: Telemetry,
    spans: InMemorySpanExporter,
    metrics: InMemoryMetricExporter,
    logs: InMemoryLogExporter,
    meters: SdkMeterProvider,
    _traces: SdkTracerProvider,
    _guard: DefaultGuard,
}

impl Observed {
    pub(crate) fn start(switch: versus::Telemetry) -> Result<Self, Failure> {
        let spans = InMemorySpanExporter::default();
        let traces = SdkTracerProvider::builder()
            .with_simple_exporter(spans.clone())
            .build();
        let metrics = InMemoryMetricExporterBuilder::new()
            .with_temporality(Temporality::Delta)
            .build();
        let meters = SdkMeterProvider::builder()
            .with_periodic_exporter(metrics.clone())
            .build();
        let logs = InMemoryLogExporter::default();
        let loggers = SdkLoggerProvider::builder()
            .with_simple_exporter(logs.clone())
            .build();
        let private = (switch == versus::Telemetry::PrivateData).to_string();
        let environment = Environment::empty().with("ENABLE_SENSITIVE_DATA", private);
        let settings = Settings::default().with_environment(environment);
        let telemetry = Telemetry::new(&settings).map_err(|error| error.to_string())?;
        let sink = OpenTelemetrySink::new()
            .with_metrics(&meters)
            .with_logs(&loggers);
        telemetry.set_sink(Arc::new(sink));
        let subscriber = tracing_subscriber::registry().with(layer(&traces));
        Ok(Self {
            telemetry,
            spans,
            metrics,
            logs,
            meters,
            _traces: traces,
            _guard: tracing::subscriber::set_default(subscriber),
        })
    }

    /// What came since the last call.
    pub(crate) fn take(&self) -> Result<Value, Failure> {
        self.meters
            .force_flush()
            .map_err(|error| error.to_string())?;
        let spans = self.spans.get_finished_spans();
        let spans = spans.map_err(|error| error.to_string())?;
        self.spans.reset();
        let logs = self.logs.get_emitted_logs();
        let logs = logs.map_err(|error| error.to_string())?;
        self.logs.reset();
        let names: Names = spans
            .iter()
            .map(|span| (span.span_context.span_id(), span.name.to_string()))
            .collect();
        let events: Vec<_> = logs
            .iter()
            .map(|log| event(&log.record, log.instrumentation.name(), &names))
            .collect();
        let taken = json!({"spans": in_order(spans, &names), "metrics": self.measured()?, "events": events});
        Ok(taken)
    }

    /// Each metric by its name, with one point for each group of attributes.
    fn measured(&self) -> Result<Map<String, Value>, Failure> {
        let finished = self.metrics.get_finished_metrics();
        let finished = finished.map_err(|error| error.to_string())?;
        self.metrics.reset();
        let mut found = Map::new();
        for scope in finished.iter().flat_map(ResourceMetrics::scope_metrics) {
            for metric in scope.metrics() {
                let mut shown = shape(metric)?;
                shown.insert("unit".into(), metric.unit().into());
                shown.insert("description".into(), metric.description().into());
                shown.insert("source".into(), scope.scope().name().into());
                found.insert(metric.name().to_owned(), shown.into());
            }
        }
        Ok(found)
    }
}

type Names = HashMap<SpanId, String>;

/// The points and the limits of a metric.
fn shape(metric: &Metric) -> Result<Map<String, Value>, Failure> {
    let is_time = metric.unit() == "s";
    let (limits, mut points): (Option<Vec<f64>>, Vec<Value>) = match metric.data() {
        AggregatedMetrics::F64(MetricData::Histogram(data)) => (
            data.data_points()
                .next()
                .map(|point| point.bounds().collect()),
            data.data_points()
                .map(|point| measured(point, is_time, number(point.sum())))
                .collect(),
        ),
        AggregatedMetrics::U64(MetricData::Histogram(data)) => (
            data.data_points()
                .next()
                .map(|point| point.bounds().collect()),
            data.data_points()
                .map(|point| measured(point, is_time, point.sum().into()))
                .collect(),
        ),
        AggregatedMetrics::U64(MetricData::Sum(data)) => {
            let points = data.data_points();
            let points = points.map(
                |point| json!({"attributes": attributes(point.attributes()), "total": point.value()}),
            );
            (None, points.collect())
        }
        _ => return Err(format!("{} has a form that is not known", metric.name())),
    };
    points.sort_by_key(|point| point.get("attributes").map(Value::to_string));
    let mut shape = Map::from_iter([("points".to_owned(), points.into())]);
    if let Some(limits) = limits {
        shape.insert("limits".into(), limits.into_iter().map(number).collect());
    }
    Ok(shape)
}

fn measured<T>(point: &HistogramDataPoint<T>, is_time: bool, sum: Value) -> Value {
    let sum = if is_time { "<time>".into() } else { sum };
    json!({"attributes": attributes(point.attributes()), "count": point.count(), "sum": sum})
}

/// Each span right after its parent, and the children of one parent in the order of their start.
fn in_order(mut spans: Vec<SpanData>, names: &Names) -> Vec<Value> {
    spans.sort_by_key(|span| span.start_time);
    let mut below: HashMap<Option<SpanId>, Vec<SpanData>> = HashMap::new();
    for span in spans {
        let parent = Some(span.parent_span_id).filter(|parent| names.contains_key(parent));
        below.entry(parent).or_default().push(span);
    }
    let mut shown = Vec::new();
    walk(None, &below, names, &mut shown);
    shown
}

fn walk(
    parent: Option<SpanId>,
    below: &HashMap<Option<SpanId>, Vec<SpanData>>,
    names: &Names,
    shown: &mut Vec<Value>,
) {
    for span in below.get(&parent).into_iter().flatten() {
        shown.push(Value::Object(show(span, names)));
        walk(Some(span.span_context.span_id()), below, names, shown);
    }
}

fn show(span: &SpanData, names: &Names) -> Map<String, Value> {
    let (status, description) = match &span.status {
        Status::Unset => ("unset", None),
        Status::Ok => ("ok", None),
        Status::Error { description } => ("error", Some(description)),
    };
    let kind = match span.span_kind {
        SpanKind::Client => "client",
        SpanKind::Server => "server",
        SpanKind::Producer => "producer",
        SpanKind::Consumer => "consumer",
        SpanKind::Internal => "internal",
    };
    let mut shown = Map::new();
    shown.insert("name".into(), span.name.as_ref().into());
    shown.insert("kind".into(), kind.into());
    shown.insert("status".into(), status.into());
    shown.insert("source".into(), span.instrumentation_scope.name().into());
    shown.insert("attributes".into(), attributes(&span.attributes));
    if let Some(description) = description.filter(|text| !text.is_empty()) {
        shown.insert("description".into(), description.as_ref().into());
    }
    if span.parent_span_id != SpanId::INVALID {
        let parent = names.get(&span.parent_span_id);
        let parent = parent.map_or("outside", String::as_str);
        shown.insert("parent".into(), parent.into());
    }
    let events: Vec<_> = span
        .events
        .iter()
        .map(|event| json!({"name": event.name, "attributes": attributes(&event.attributes)}))
        .collect();
    if !events.is_empty() {
        shown.insert("events".into(), events.into());
    }
    let links: Vec<_> = span
        .links
        .iter()
        .map(|link| names.get(&link.span_context.span_id()))
        .map(|name| name.map_or("outside", String::as_str))
        .collect();
    if !links.is_empty() {
        shown.insert("links".into(), links.into());
    }
    shown
}

fn event(record: &SdkLogRecord, source: &str, names: &Names) -> Value {
    let attributes: Map<_, _> = record
        .attributes_iter()
        .map(|(name, value)| (name.to_string(), whole(value)))
        .collect();
    let span = record.trace_context();
    json!({
        "name": record.event_name(),
        "attributes": attributes,
        "body": record.body().map(whole),
        "span": span.and_then(|context| names.get(&context.span_id)),
        "source": source,
    })
}

fn attributes<'a>(attributes: impl IntoIterator<Item = &'a KeyValue>) -> Value {
    let named = attributes.into_iter().map(|attribute| {
        let value = match &attribute.value {
            Attribute::Bool(value) => (*value).into(),
            Attribute::I64(value) => (*value).into(),
            Attribute::F64(value) => number(*value),
            Attribute::String(value) => text(value.as_str()),
            Attribute::Array(Array::Bool(values)) => values.clone().into(),
            Attribute::Array(Array::I64(values)) => values.clone().into(),
            Attribute::Array(Array::F64(values)) => values.iter().copied().map(number).collect(),
            Attribute::Array(Array::String(values)) => {
                values.iter().map(|value| text(value.as_str())).collect()
            }
            other => other.to_string().into(),
        };
        (attribute.key.to_string(), value)
    });
    // Sorted, because the points of a metric are in the order of their attributes.
    let named: BTreeMap<_, _> = named.collect();
    Value::Object(named.into_iter().collect())
}

/// A whole attribute or body. Only here a text can hold JSON of the framework: a text further inside is a value of its own.
fn whole(value: &AnyValue) -> Value {
    match value {
        AnyValue::String(value) => text(value.as_str()),
        other => any(other),
    }
}

fn any(value: &AnyValue) -> Value {
    match value {
        AnyValue::Int(value) => (*value).into(),
        AnyValue::Double(value) => number(*value),
        AnyValue::String(value) => value.as_str().into(),
        AnyValue::Boolean(value) => (*value).into(),
        AnyValue::ListAny(values) => values.iter().map(any).collect(),
        AnyValue::Map(values) => {
            let named = values
                .iter()
                .map(|(name, value)| (name.to_string(), any(value)));
            Value::Object(named.collect())
        }
        other => format!("{other:?}").into(),
    }
}

/// A text that holds JSON becomes `{"json": ...}`, because its spaces belong to a language.
fn text(value: &str) -> Value {
    if value.starts_with(['[', '{'])
        && let Ok(json) = serde_json::from_str::<Value>(value)
    {
        return json!({"json": json});
    }
    value.into()
}

/// A whole number has no point: Python and Rust write it in the same way.
fn number(value: f64) -> Value {
    let short = format!("{value}");
    let whole = short.parse::<i64>().map(Value::from);
    whole.unwrap_or_else(|_| value.into())
}
