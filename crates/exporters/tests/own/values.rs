//! Values of the variables and of the program.

use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::ErrorKind;
use agent_framework_exporters::{Compression, Setup};

use opentelemetry_sdk::metrics::Temporality;

use super::settings;

const ENDPOINT: (&str, &str) = ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://localhost:4317");

#[test]
fn a_variable_for_one_kind_of_telemetry_wins_over_the_common_one() {
    let settings = settings(&[
        ENDPOINT,
        ("OTEL_EXPORTER_OTLP_TIMEOUT", "2500"),
        ("OTEL_EXPORTER_OTLP_TRACES_TIMEOUT", "100"),
        ("OTEL_EXPORTER_OTLP_COMPRESSION", "gzip"),
        ("OTEL_EXPORTER_OTLP_TRACES_COMPRESSION", "none"),
        ("OTEL_EXPORTER_OTLP_HEADERS", "a=1,b=x%20y%"),
        ("OTEL_EXPORTER_OTLP_TRACES_HEADERS", "a=2"),
    ]);
    let targets = Setup::new().plan(&settings).unwrap().targets;
    let (traces, metrics) = (&targets[0], &targets[1]);
    assert_eq!(traces.timeout, Duration::from_millis(100));
    assert_eq!(metrics.timeout, Duration::from_millis(2500));
    assert_eq!(traces.compression, Compression::None);
    assert_eq!(metrics.compression, Compression::Gzip);
    assert_eq!(traces.headers["a"], "2");
    assert_eq!(metrics.headers["a"], "1");
    assert_eq!(traces.headers["b"], "x y%");
}

#[test]
fn the_variables_know_deflate_and_the_form_of_the_sums() {
    let settings = settings(&[
        ENDPOINT,
        ("OTEL_EXPORTER_OTLP_COMPRESSION", "deflate"),
        ("OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE", "Delta"),
    ]);
    let targets = Setup::new().plan(&settings).unwrap().targets;
    for target in &targets {
        assert_eq!(target.compression, Compression::Deflate);
        assert_eq!(target.temporality, Temporality::Delta);
    }
    let program = Setup::new().otlp_compression(Compression::None);
    for target in program.plan(&settings).unwrap().targets {
        assert_eq!(target.compression, Compression::None);
    }
}

#[test]
fn an_address_without_a_scheme_is_safe_for_grpc() {
    let endpoint = |variables: &[(&str, &str)]| {
        let setup = Setup::new().otlp_endpoint("collector:4317");
        let setup = setup.otlp_headers([("key", "1")]);
        let mut targets = setup.plan(&settings(variables)).unwrap().targets;
        let traces = targets.remove(0);
        // The address is the one of the program, so the headers go there.
        assert_eq!(traces.headers.len(), 1);
        traces.endpoint
    };
    assert_eq!(endpoint(&[]), "https://collector:4317");
    let open = ("OTEL_EXPORTER_OTLP_INSECURE", "true");
    assert_eq!(endpoint(&[open]), "http://collector:4317");
}

#[test]
fn a_wrong_value_is_an_error_that_does_not_show_it() {
    let wrong = [
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "ftp://key-7@host"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "key-7"),
        ("OTEL_EXPORTER_OTLP_COMPRESSION", "key-7"),
        ("OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE", "key-7"),
        ("OTEL_EXPORTER_OTLP_TIMEOUT", "key-7"),
        ("OTEL_EXPORTER_OTLP_HEADERS", "a=key-7%0a"),
    ];
    for (name, value) in wrong {
        let settings = settings(&[
            ("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "http://a:1"),
            (name, value),
        ]);
        let error = Setup::new().plan(&settings).map(|_| name).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{name}");
        assert!(!format!("{error} {error:?}").contains("key-7"), "{error}");
    }
}

#[test]
fn a_wrong_value_changes_nothing() {
    let variables = [ENDPOINT, ("OTEL_EXPORTER_OTLP_TIMEOUT", "long")];
    let telemetry = Telemetry::new(&settings(&variables)).unwrap();
    let setup = Setup::new().sensitive_data(true);
    assert!(setup.start(&telemetry).is_err());
    assert!(!telemetry.is_sensitive());
}

#[test]
fn without_a_runtime_a_target_is_an_error_and_no_panic() {
    let telemetry = Telemetry::new(&settings(&[ENDPOINT])).unwrap();
    let error = Setup::new().start(&telemetry).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
}
