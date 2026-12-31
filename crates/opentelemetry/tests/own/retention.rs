//! The measurements of a durable agent. They have their own meter, and most of them are counters.

use std::collections::BTreeMap;

use agent_framework_core::telemetry::metrics::retention;
use agent_framework_core::telemetry::{Amount, TelemetrySink as _};
use agent_framework_opentelemetry::OpenTelemetrySink;
use opentelemetry::{KeyValue, Value};
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, SdkMeterProvider};

#[test]
fn counters_and_histograms_of_retention_go_to_the_meter_of_python() {
    let exporter = InMemoryMetricExporter::default();
    let meters = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let sink = OpenTelemetrySink::new().with_metrics(&meters);
    let attributes = vec![
        ("outcome", "staged".into()),
        ("deletion_staged", true.into()),
    ];
    for metric in retention::ALL {
        for number in [3, 4] {
            sink.measure(&metric, Amount::Count(number), &attributes);
        }
    }
    meters.force_flush().unwrap();

    let mut found = BTreeMap::new();
    for resource in exporter.get_finished_metrics().unwrap() {
        for scope in resource.scope_metrics() {
            assert_eq!(scope.scope().name(), "agent_framework.durabletask");
            for metric in scope.metrics() {
                let (kind, sum, attributes) = match metric.data() {
                    AggregatedMetrics::U64(MetricData::Sum(data)) => {
                        assert!(data.is_monotonic());
                        let point = data.data_points().next().unwrap();
                        ("sum", point.value(), point.attributes().cloned().collect())
                    }
                    AggregatedMetrics::U64(MetricData::Histogram(data)) => {
                        let point = data.data_points().next().unwrap();
                        assert!(point.bounds().count() > 1);
                        (
                            "histogram",
                            point.sum(),
                            point.attributes().cloned().collect(),
                        )
                    }
                    _ => panic!("{} has another form", metric.name()),
                };
                let mut attributes: Vec<KeyValue> = attributes;
                attributes.sort_by(|left, right| left.key.cmp(&right.key));
                assert_eq!(attributes[0].value, Value::Bool(true));
                assert_eq!(attributes[1].value.as_str(), "staged");
                found.insert(
                    metric.name().to_owned(),
                    (kind, metric.unit().to_owned(), sum),
                );
            }
        }
    }
    assert_eq!(found.len(), 9);
    for metric in retention::ALL {
        let is_histogram =
            ["durable.retention.budget", "durable.retention.state.size"].contains(&metric.name);
        let kind = if is_histogram { "histogram" } else { "sum" };
        assert_eq!(found[metric.name], (kind, metric.unit.to_owned(), 7));
    }
}
