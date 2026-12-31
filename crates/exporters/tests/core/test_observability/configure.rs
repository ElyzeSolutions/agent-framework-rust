//! What a set-up switches on.

use agent_framework_core::Settings;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_exporters::{Exporters, Setup};

use super::{plan, settings, settings_of_file};

const CONSOLE: &str = "ENABLE_CONSOLE_EXPORTERS";
const PORT: &str = "VS_CODE_EXTENSION_PORT";
/// The telemetry is off until the set-up.
const OFF: (&str, &str) = ("ENABLE_INSTRUMENTATION", "false");

fn start(setup: Setup, settings: &Settings) -> (Telemetry, Exporters) {
    let telemetry = Telemetry::new(settings).unwrap();
    let exporters = setup.start(&telemetry).unwrap();
    (telemetry, exporters)
}

#[test]
fn test_console_exporters_opt_in_false() {
    assert!(!plan(&Setup::new(), &[(CONSOLE, "false")]).console);
}

#[test]
fn test_console_exporters_opt_in_true() {
    assert!(plan(&Setup::new(), &[(CONSOLE, "true")]).console);
}

#[test]
fn test_console_exporters_default_false() {
    assert!(!plan(&Setup::new(), &[]).console);
}

#[test]
fn test_configure_otel_providers_reads_env_console_exporters() {
    let settings = settings(&[OFF, (CONSOLE, "true")]);
    let (telemetry, exporters) = start(Setup::new(), &settings);
    assert!(telemetry.is_on());
    assert!(exporters.traces().is_some());
    assert!(exporters.metrics().is_some());
    assert!(exporters.logs().is_some());
}

#[test]
fn test_configure_otel_providers_explicit_console_exporters_overrides_env() {
    let settings = settings(&[OFF, (CONSOLE, "true")]);
    let (_, exporters) = start(Setup::new().console(false), &settings);
    assert!(exporters.is_empty());
}

#[test]
fn test_configure_otel_providers_reads_env_sensitive_data() {
    let settings = settings(&[OFF, ("ENABLE_SENSITIVE_DATA", "true")]);
    let (telemetry, _) = start(Setup::new(), &settings);
    assert!(telemetry.is_on());
    assert!(telemetry.is_sensitive());
}

#[test]
fn test_configure_otel_providers_explicit_param_overrides_env() {
    let settings = settings(&[OFF, ("ENABLE_SENSITIVE_DATA", "true")]);
    let (telemetry, _) = start(Setup::new().sensitive_data(false), &settings);
    assert!(telemetry.is_on());
    assert!(!telemetry.is_sensitive());
}

#[test]
fn test_configure_otel_providers_reads_env_vs_code_port() {
    let plan_of = |port| plan(&Setup::new(), &[OFF, (PORT, port)]);
    let plan = plan_of("4317");
    assert_eq!(plan.targets.len(), 3);
    for target in &plan.targets {
        assert_eq!(target.endpoint, "http://localhost:4317");
        assert_eq!(target.headers.len(), 0);
    }
    // The telemetry must not stop a program, only because a port is wrong.
    assert_eq!(plan_of("many").targets.len(), 0);
}

#[test]
fn test_configure_otel_providers_with_env_file_path() {
    let settings = settings_of_file("ENABLE_INSTRUMENTATION=true\n");
    let (telemetry, _) = start(Setup::new().sensitive_data(true), &settings);
    assert!(telemetry.is_on());
    assert!(telemetry.is_sensitive());
}

#[test]
fn test_configure_otel_providers_with_env_file_and_vs_code_port() {
    let settings = settings_of_file("ENABLE_INSTRUMENTATION=true\n");
    let plan = Setup::new().vs_code_port(4317).plan(&settings).unwrap();
    assert_eq!(plan.targets.len(), 3);
}

#[test]
fn test_disable_instrumentation_is_sticky_against_configure_otel_providers() {
    let telemetry = Telemetry::new(&settings(&[])).unwrap();
    telemetry.disable();
    let setup = Setup::new().sensitive_data(true).console(true);
    let exporters = setup.start(&telemetry).unwrap();
    assert!(!telemetry.is_on());
    assert!(!telemetry.is_sensitive());
    assert!(exporters.is_empty());
}

#[test]
fn test_observability_settings_configure_not_enabled() {
    let telemetry = Telemetry::new(&settings(&[OFF, (CONSOLE, "true")])).unwrap();
    telemetry.disable();
    assert!(Setup::new().start(&telemetry).unwrap().is_empty());
}
