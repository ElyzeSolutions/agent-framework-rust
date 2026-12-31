//! What no test of Microsoft checks about the exporters.
#![cfg(test)]

mod grpc;
mod http;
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

/// Makes one span.
fn work(exporters: &Exporters) {
    let subscriber = tracing_subscriber::registry().with(exporters.layer());
    tracing::subscriber::with_default(subscriber, || tracing::info_span!("work").in_scope(|| ()));
}
