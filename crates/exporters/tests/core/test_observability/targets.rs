//! Addresses, headers and other values of the targets.

use std::time::Duration;

use agent_framework_exporters::{Compression, Protocol, Setup, Signal};

use super::{endpoints, headers, plan, settings_of_file, target};

const ENDPOINT: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";
const TRACES: &str = "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT";
const METRICS: &str = "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT";
const LOGS: &str = "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT";
const PROTOCOL: &str = "OTEL_EXPORTER_OTLP_PROTOCOL";
const HEADERS: &str = "OTEL_EXPORTER_OTLP_HEADERS";
const NONE: [(&str, &str); 0] = [];

#[test]
fn test_get_exporters_from_env_with_grpc_endpoint() {
    let variables = [(ENDPOINT, "http://localhost:4317"), (PROTOCOL, "grpc")];
    let plan = plan(&Setup::new(), &variables);
    assert_eq!(plan.targets.len(), 3);
    assert!(plan.targets.iter().all(|t| t.protocol == Protocol::Grpc));
}

#[test]
fn test_get_exporters_from_env_with_http_endpoint() {
    let variables = [(ENDPOINT, "http://localhost:4318"), (PROTOCOL, "http")];
    let plan = plan(&Setup::new(), &variables);
    assert_eq!(plan.targets.len(), 3);
    assert!(plan.targets.iter().all(|t| t.protocol == Protocol::Http));
}

#[test]
fn test_get_exporters_from_env_with_individual_endpoints() {
    let variables = [
        (TRACES, "http://localhost:4317"),
        (METRICS, "http://localhost:4318"),
        (LOGS, "http://localhost:4319"),
        (PROTOCOL, "grpc"),
    ];
    let plan = plan(&Setup::new(), &variables);
    let expected = [4317, 4318, 4319].map(|port| format!("http://localhost:{port}"));
    assert_eq!(endpoints(&plan), expected.each_ref().map(String::as_str));
}

#[test]
fn test_get_exporters_from_env_with_headers() {
    let variables = [
        (ENDPOINT, "http://localhost:4317"),
        (PROTOCOL, "grpc"),
        (HEADERS, "key1=value1,key2=value2"),
    ];
    let plan = plan(&Setup::new(), &variables);
    for signal in [Signal::Traces, Signal::Metrics, Signal::Logs] {
        let expected = [("key1", "value1"), ("key2", "value2")];
        assert_eq!(headers(&plan, signal), expected);
    }
}

#[test]
fn test_get_exporters_from_env_with_signal_specific_headers() {
    let variables = [
        (TRACES, "http://localhost:4317"),
        ("OTEL_EXPORTER_OTLP_TRACES_HEADERS", "trace-key=trace-value"),
        (PROTOCOL, "grpc"),
    ];
    let plan = plan(&Setup::new(), &variables);
    assert_eq!(plan.targets.len(), 1);
    assert_eq!(
        headers(&plan, Signal::Traces),
        [("trace-key", "trace-value")]
    );
}

#[test]
fn test_get_exporters_from_env_without_env_vars() {
    assert_eq!(plan(&Setup::new(), &[]).targets.len(), 0);
}

#[test]
fn test_get_exporters_from_env_no_endpoints() {
    // The other values alone make no target.
    let variables = [(PROTOCOL, "grpc"), (HEADERS, "a=b"), (ENDPOINT, "")];
    assert_eq!(plan(&Setup::new(), &variables).targets.len(), 0);
}

#[test]
fn test_get_exporters_from_env_http_base_endpoint_appends_signal_paths() {
    let variables = [
        (ENDPOINT, "http://localhost:4318"),
        (PROTOCOL, "http/protobuf"),
    ];
    let expected = [
        "http://localhost:4318/v1/traces",
        "http://localhost:4318/v1/metrics",
        "http://localhost:4318/v1/logs",
    ];
    assert_eq!(endpoints(&plan(&Setup::new(), &variables)), expected);
}

#[test]
fn test_get_exporters_from_env_http_base_endpoint_trailing_slash() {
    let variables = [
        (ENDPOINT, "http://localhost:4318/"),
        (PROTOCOL, "http/protobuf"),
    ];
    let expected = [
        "http://localhost:4318/v1/traces",
        "http://localhost:4318/v1/metrics",
        "http://localhost:4318/v1/logs",
    ];
    assert_eq!(endpoints(&plan(&Setup::new(), &variables)), expected);
}

#[test]
fn test_get_exporters_from_env_http_signal_specific_used_verbatim() {
    let variables = [
        (ENDPOINT, "http://localhost:4318"),
        (TRACES, "http://traces.example.com/custom/path"),
        (PROTOCOL, "http/protobuf"),
    ];
    let expected = [
        "http://traces.example.com/custom/path",
        "http://localhost:4318/v1/metrics",
        "http://localhost:4318/v1/logs",
    ];
    assert_eq!(endpoints(&plan(&Setup::new(), &variables)), expected);
}

#[test]
fn test_get_exporters_from_env_grpc_base_endpoint_unchanged() {
    let variables = [(ENDPOINT, "http://localhost:4317"), (PROTOCOL, "grpc")];
    let expected = ["http://localhost:4317"; 3];
    assert_eq!(endpoints(&plan(&Setup::new(), &variables)), expected);
}

#[test]
fn test_get_exporters_from_env_params_override_env() {
    let variables = [
        (ENDPOINT, "http://env-endpoint:4317"),
        (PROTOCOL, "grpc"),
        (HEADERS, "from-env=1"),
    ];
    let setup = Setup::new()
        .otlp_endpoint("http://param-endpoint:4317")
        .otlp_protocol(Protocol::Http)
        .otlp_headers([("from-param", "2")])
        .otlp_timeout(Duration::from_secs(5))
        .otlp_compression(Compression::Gzip);
    let plan = plan(&setup, &variables);
    let traces = target(&plan, Signal::Traces);
    assert_eq!(traces.protocol, Protocol::Http);
    assert_eq!(traces.endpoint, "http://param-endpoint:4317/v1/traces");
    assert_eq!(headers(&plan, Signal::Traces), [("from-param", "2")]);
    assert_eq!(traces.timeout, Duration::from_secs(5));
    assert_eq!(traces.compression, Compression::Gzip);
}

#[test]
fn test_get_exporters_from_env_signal_specific_env_wins_over_param() {
    let setup = Setup::new().otlp_endpoint("http://param-endpoint:4317");
    let plan = plan(&setup, &[(TRACES, "http://traces-env:4317")]);
    let param = "http://param-endpoint:4317";
    assert_eq!(endpoints(&plan), ["http://traces-env:4317", param, param]);
}

#[test]
fn test_configure_otel_providers_otlp_params() {
    let setup = Setup::new()
        .otlp_endpoint("http://custom:4317")
        .otlp_protocol(Protocol::Grpc)
        .otlp_headers([("Authorization", "Bearer token")])
        .otlp_timeout(Duration::from_millis(7500))
        .otlp_compression(Compression::Gzip);
    let plan = plan(&setup, &[]);
    let traces = target(&plan, Signal::Traces);
    assert_eq!(traces.endpoint, "http://custom:4317");
    let expected = [("authorization", "Bearer token")];
    assert_eq!(headers(&plan, Signal::Traces), expected);
    assert_eq!(traces.timeout, Duration::from_millis(7500));
    assert_eq!(traces.compression, Compression::Gzip);
}

#[test]
fn test_get_exporters_from_env_passes_empty_headers_through_not_none() {
    let setup = Setup::new()
        .otlp_endpoint("http://collector:4317")
        .otlp_headers(NONE);
    let plan = plan(&setup, &[(HEADERS, "Authorization=Bearer env-secret")]);
    for signal in [Signal::Traces, Signal::Metrics, Signal::Logs] {
        assert_eq!(headers(&plan, signal), NONE);
    }
}

#[test]
fn test_get_exporters_from_env_withholds_programmatic_headers_on_origin_mismatch() {
    let setup = Setup::new()
        .otlp_endpoint("http://my-collector:4317")
        .otlp_headers([("Authorization", "Bearer secret")]);
    let elsewhere = [
        "http://other-host:4317",
        "https://my-collector:4317",
        "http://my-collector:4318",
        "http://my-collector:4317@other-host",
    ];
    for other in elsewhere {
        let plan = plan(&setup, &[(TRACES, other)]);
        assert_eq!(headers(&plan, Signal::Traces), NONE, "{other}");
        let expected = [("authorization", "Bearer secret")];
        assert_eq!(headers(&plan, Signal::Metrics), expected);
        assert_eq!(headers(&plan, Signal::Logs), expected);
    }
}

#[test]
fn test_get_exporters_from_env_env_only_headers_unaffected_by_origin_guard() {
    let variables = [
        (ENDPOINT, "http://my-collector:4317"),
        (HEADERS, "Authorization=Bearer env-secret"),
        (TRACES, "http://other-host:4317"),
    ];
    let plan = plan(&Setup::new(), &variables);
    let expected = [("authorization", "Bearer env-secret")];
    assert_eq!(headers(&plan, Signal::Traces), expected);
}

#[test]
fn test_create_otlp_exporters_grpc_with_single_endpoint() {
    let setup = Setup::new().otlp_endpoint("http://localhost:4317");
    let plan = plan(&setup.otlp_protocol(Protocol::Grpc), &[]);
    assert_eq!(endpoints(&plan), ["http://localhost:4317"; 3]);
}

#[test]
fn test_create_otlp_exporters_http_with_single_endpoint() {
    let setup = Setup::new().otlp_endpoint("http://localhost:4318");
    let plan = plan(&setup.otlp_protocol(Protocol::Http), &[]);
    assert_eq!(plan.targets.len(), 3);
}

#[test]
fn test_create_otlp_exporters_with_individual_endpoints() {
    let variables = [
        (TRACES, "http://localhost:4317"),
        (LOGS, "http://localhost:4319"),
    ];
    let plan = plan(&Setup::new(), &variables);
    let signals: Vec<_> = plan.targets.iter().map(|target| target.signal).collect();
    assert_eq!(signals, [Signal::Traces, Signal::Logs]);
}

#[test]
fn test_create_otlp_exporters_with_headers() {
    let setup = Setup::new()
        .otlp_endpoint("http://localhost:4317")
        .otlp_headers([("Authorization", "Bearer token")]);
    let plan = plan(&setup, &[]);
    assert_eq!(plan.targets.len(), 3);
    for target in &plan.targets {
        assert_eq!(target.headers["authorization"], "Bearer token");
        // A program can write the plan into its log.
        assert!(!format!("{target:?}").contains("Bearer"));
    }
}

#[test]
fn test_create_otlp_exporters_no_endpoints() {
    let setup = Setup::new().otlp_protocol(Protocol::Grpc);
    assert_eq!(plan(&setup, &[]).targets.len(), 0);
}

/// The headers that a list in the variable gives.
fn parsed(list: &str) -> Vec<(String, String)> {
    let variables = [(ENDPOINT, "http://localhost:4317"), (HEADERS, list)];
    let plan = plan(&Setup::new(), &variables);
    let headers = headers(&plan, Signal::Traces).into_iter();
    headers.map(|(n, v)| (n.to_owned(), v.to_owned())).collect()
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = pairs.iter();
    pairs
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn test_parse_headers_valid() {
    let expected = pairs(&[("key1", "value1"), ("key2", "value2")]);
    assert_eq!(parsed("key1=value1,key2=value2"), expected);
}

#[test]
fn test_parse_headers_with_spaces() {
    let expected = pairs(&[("key1", "value1"), ("key2", "value2")]);
    assert_eq!(parsed("key1 = value1 , key2 = value2 "), expected);
}

#[test]
fn test_parse_headers_empty_string() {
    assert_eq!(parsed(""), pairs(&[]));
}

#[test]
fn test_parse_headers_invalid_format() {
    let expected = pairs(&[("key", "value")]);
    assert_eq!(parsed("invalid,key=value,=nameless"), expected);
}

#[test]
fn test_get_exporters_from_env_with_env_file_path() {
    let nothing = settings_of_file("SOME_VAR=value\n");
    assert_eq!(Setup::new().plan(&nothing).unwrap().targets.len(), 0);
    let endpoint = settings_of_file("OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317\n");
    assert_eq!(Setup::new().plan(&endpoint).unwrap().targets.len(), 3);
}
