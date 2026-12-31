//! What a service really gets. The library adds the headers of the process by itself, so these tests start a process with such headers.

use std::process::Command;
use std::time::Duration;

use agent_framework_core::Settings;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_exporters::{Protocol, Setup};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tracing_subscriber::layer::SubscriberExt as _;

const HEADERS: &str = "OTEL_EXPORTER_OTLP_HEADERS";
const CHILD: &str = "AF_TEST_CHILD";
const NONE: [(&str, &str); 0] = [];

/// Runs the test again in a process that has a key for another service. True in that process.
fn is_child(test: &str) -> bool {
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let done = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(CHILD, "1")
        .env(HEADERS, "authorization=Bearer%20env-secret,x-env=1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&done.stdout);
    assert!(done.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
    false
}

/// The head of the first request that a span makes.
async fn head(setup: Setup) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut seen = Vec::new();
        let mut part = [0; 4096];
        while !seen.windows(4).any(|end| end == b"\r\n\r\n") {
            let count = stream.read(&mut part).await.unwrap();
            assert_ne!(count, 0);
            seen.extend_from_slice(&part[..count]);
        }
        let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        stream.write_all(answer).await.unwrap();
        String::from_utf8_lossy(&seen).to_lowercase()
    });
    let setup = setup.otlp_endpoint(address).otlp_protocol(Protocol::Http);
    let telemetry = Telemetry::new(&Settings::default()).unwrap();
    let exporters = setup.start(&telemetry).unwrap();
    let subscriber = tracing_subscriber::registry().with(exporters.layer());
    tracing::subscriber::with_default(subscriber, || tracing::info_span!("work").in_scope(|| ()));
    exporters.flush().await.unwrap();
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, server).await.unwrap().unwrap()
}

#[tokio::test]
async fn test_construct_otlp_exporter_shields_headers_env_for_resolved_headers() {
    let name = "test_observability::sent::test_construct_otlp_exporter_shields_headers_env_for_resolved_headers";
    if !is_child(name) {
        return;
    }
    let head = head(Setup::new().otlp_headers(NONE)).await;
    assert!(head.starts_with("post /v1/traces http/1.1"), "{head}");
    assert!(
        head.contains("content-type: application/x-protobuf"),
        "{head}"
    );
    assert!(
        !head.contains("env-secret") && !head.contains("x-env"),
        "{head}"
    );
}

#[tokio::test]
async fn test_construct_otlp_exporter_does_not_shield_when_no_headers_resolved() {
    let name = "test_observability::sent::test_construct_otlp_exporter_does_not_shield_when_no_headers_resolved";
    if !is_child(name) {
        return;
    }
    let head = head(Setup::new()).await;
    assert!(head.contains("authorization: bearer env-secret"), "{head}");
    assert!(head.contains("x-env: 1"), "{head}");
}
