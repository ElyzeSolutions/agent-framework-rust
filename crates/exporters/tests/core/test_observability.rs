//! `core/tests/core/test_observability.py`: the set-up of exporters.
//!
//! Python looks at the arguments of its inner functions. Here a test looks at the plan of a set-up, or at what an exporter got.

mod configure;
mod providers;
mod resource;
mod sent;
mod targets;

use agent_framework_core::{Environment, Settings};
use agent_framework_exporters::{Plan, Setup, Signal, Target};

/// Settings that see only these variables.
fn settings(variables: &[(&str, &str)]) -> Settings {
    let environment = Environment::empty();
    let environment = variables
        .iter()
        .fold(environment, |all, (name, value)| all.with(*name, *value));
    Settings::default().with_environment(environment)
}

/// Settings from a `.env` file with this text.
fn settings_of_file(text: &str) -> Settings {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let name = format!("af-exporters-{}-{number}.env", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, text).unwrap();
    let settings = settings(&[]).with_env_file(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    settings
}

fn plan(setup: &Setup, variables: &[(&str, &str)]) -> Plan {
    setup.plan(&settings(variables)).unwrap()
}

fn target(plan: &Plan, signal: Signal) -> &Target {
    let mut targets = plan.targets.iter();
    targets.find(|target| target.signal == signal).unwrap()
}

/// The addresses for spans, measurements and logs.
fn endpoints(plan: &Plan) -> [&str; 3] {
    [Signal::Traces, Signal::Metrics, Signal::Logs]
        .map(|signal| target(plan, signal).endpoint.as_str())
}

/// The headers with their values.
fn headers(plan: &Plan, signal: Signal) -> Vec<(&str, &str)> {
    let headers = target(plan, signal).headers.iter();
    headers
        .map(|(name, value)| (name.as_str(), value.to_str().unwrap()))
        .collect()
}
