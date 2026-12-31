//! What no test of Microsoft checks about the exporters.
#![cfg(test)]

mod grpc;
mod http;
mod service;
mod tls;
mod values;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{Environment, Settings};
use agent_framework_exporters::{Exporters, Setup};
use tracing_subscriber::layer::SubscriberExt as _;

fn settings(variables: &[(&str, &str)]) -> Settings {
    let environment = Environment::empty();
    let environment = variables
        .iter()
        .fold(environment, |all, (name, value)| all.with(*name, *value));
    Settings::default().with_environment(environment)
}

fn start(setup: Setup) -> Exporters {
    let telemetry = Telemetry::new(&settings(&[])).unwrap();
    setup.start(&telemetry).unwrap()
}

/// The libraries take the headers and the compression of the process. So a test about them runs in a process that has some for another
/// service.
const OTHER_SERVICE: [(&str, &str); 2] = [
    ("OTEL_EXPORTER_OTLP_COMPRESSION", "gzip"),
    (
        "OTEL_EXPORTER_OTLP_HEADERS",
        "authorization=env-secret,x-env=1",
    ),
];

/// Makes one span.
fn work(exporters: &Exporters) {
    let subscriber = tracing_subscriber::registry().with(exporters.layer());
    tracing::subscriber::with_default(subscriber, || tracing::info_span!("work").in_scope(|| ()));
}
