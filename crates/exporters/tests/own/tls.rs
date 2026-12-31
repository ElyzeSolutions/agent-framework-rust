//! Connections with own certificates.

use std::fs;
use std::path::Path;
use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Secret, SettingValue as _};
use agent_framework_exporters::{Exporters, Protocol, Setup};
use rcgen::{CertifiedKey, KeyPair, generate_simple_self_signed};
use tonic::transport::{Certificate, Identity, ServerTlsConfig};

use super::service::Service;
use super::{settings, work};

fn own(name: &str) -> CertifiedKey<KeyPair> {
    generate_simple_self_signed([name.to_owned()]).unwrap()
}

/// A service that takes only a caller with this certificate.
async fn service(caller: &CertifiedKey<KeyPair>) -> (Service, u16, String) {
    let server = own("localhost");
    let identity = Identity::from_pem(server.cert.pem(), server.signing_key.serialize_pem());
    let tls = ServerTlsConfig::new()
        .identity(identity)
        .client_ca_root(Certificate::from_pem(caller.cert.pem()));
    let service = Service::default();
    let port = service.run(None, Some(tls)).await;
    (service, port, server.cert.pem())
}

async fn send(exporters: &Exporters) -> bool {
    work(exporters);
    let limit = Duration::from_secs(30);
    let done = tokio::time::timeout(limit, exporters.flush()).await;
    done.unwrap().is_ok()
}

/// Puts the variables into files, as a program in a container has them.
fn variables(folder: &Path, texts: [(&'static str, &str); 3]) -> Vec<(&'static str, String)> {
    let files = texts.into_iter().map(|(name, text)| {
        let path = folder.join(name);
        fs::write(&path, text).unwrap();
        (name, path.display().to_string())
    });
    files.collect()
}

#[tokio::test]
async fn the_variables_name_files_with_certificates() {
    let folder = tempfile::tempdir().unwrap();
    for protocol in ["grpc", "http/protobuf"] {
        let caller = own("caller");
        let (service, port, trusted) = service(&caller).await;
        let key = caller.signing_key.serialize_pem();
        let mut all = variables(
            folder.path(),
            [
                ("OTEL_EXPORTER_OTLP_CERTIFICATE", &trusted),
                (
                    "OTEL_EXPORTER_OTLP_TRACES_CLIENT_CERTIFICATE",
                    &caller.cert.pem(),
                ),
                ("OTEL_EXPORTER_OTLP_CLIENT_KEY", &key),
            ],
        );
        let endpoint = match protocol {
            "grpc" => format!("https://localhost:{port}"),
            _ => format!("https://localhost:{port}/v1/traces"),
        };
        all.push(("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", endpoint));
        all.push(("OTEL_EXPORTER_OTLP_PROTOCOL", protocol.to_owned()));
        let start = |count: usize| {
            let without = all.iter().skip(count);
            let pairs: Vec<_> = without.map(|(name, text)| (*name, text.as_str())).collect();
            let telemetry = Telemetry::new(&settings(&pairs)).unwrap();
            Setup::new().start(&telemetry).unwrap()
        };
        assert!(send(&start(0)).await, "{protocol}");
        // The service for gRPC sees the span. An answer to HTTP comes only after the handshake too.
        assert_eq!(service.seen().len(), usize::from(protocol == "grpc"));
        // Without the first variable nobody trusts the service.
        assert!(!send(&start(1)).await, "{protocol}");
    }
}

#[tokio::test]
async fn the_program_gives_certificates_as_texts() {
    for protocol in ["grpc", "http/protobuf"] {
        let caller = own("caller");
        let (_, port, trusted) = service(&caller).await;
        let endpoint = match protocol {
            "grpc" => format!("https://localhost:{port}"),
            _ => format!("https://localhost:{port}/v1/traces"),
        };
        let variables = [("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", endpoint.as_str())];
        let setup = || {
            let protocol = Protocol::read(protocol).unwrap();
            Setup::new()
                .otlp_protocol(protocol)
                .otlp_certificate(trusted.as_str())
        };
        let key = Secret::from(caller.signing_key.serialize_pem());
        let known = setup().otlp_identity(caller.cert.pem(), &key);
        for (setup, works) in [(known, true), (setup(), false)] {
            let telemetry = Telemetry::new(&settings(&variables)).unwrap();
            let exporters = setup.start(&telemetry).unwrap();
            assert_eq!(send(&exporters).await, works, "{protocol}");
        }
    }
}

const SAFE: (&str, &str) = ("OTEL_EXPORTER_OTLP_ENDPOINT", "https://localhost:1");

#[test]
fn a_missing_file_is_an_error_with_the_name_of_its_variable() {
    for name in ["CERTIFICATE", "CLIENT_CERTIFICATE", "CLIENT_KEY"] {
        let name = format!("OTEL_EXPORTER_OTLP_{name}");
        let settings = settings(&[SAFE, (&name, "/nowhere/key-7.pem")]);
        let error = Setup::new().plan(&settings).map(|_| ()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(&name), "{error}");
        assert!(!error.message().contains("key-7"), "{error}");
    }
}

#[test]
fn a_certificate_without_a_key_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("own.pem");
    fs::write(&path, own("caller").cert.pem()).unwrap();
    let path = path.display().to_string();
    let settings = settings(&[SAFE, ("OTEL_EXPORTER_OTLP_CLIENT_CERTIFICATE", &path)]);
    let error = Setup::new().plan(&settings).map(|_| ()).unwrap_err();
    assert!(
        error.message().contains("OTEL_EXPORTER_OTLP_CLIENT_KEY"),
        "{error}"
    );
}

#[test]
fn a_connection_without_encryption_reads_no_files() {
    let open = ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://localhost:1");
    let settings = settings(&[open, ("OTEL_EXPORTER_OTLP_CERTIFICATE", "/nowhere")]);
    let plan = Setup::new().plan(&settings).unwrap();
    assert!(!plan.targets[0].tls.has_own_trust());
}

#[tokio::test]
async fn a_text_that_is_no_certificate_is_an_error_at_the_start() {
    for protocol in [Protocol::Grpc, Protocol::Http] {
        for (certificate, key) in [("key-7", None), ("", None), (SAFE.0, Some("key-7"))] {
            let telemetry = Telemetry::new(&settings(&[SAFE])).unwrap();
            let setup = Setup::new().otlp_protocol(protocol);
            let setup = match key {
                None => setup.otlp_certificate(certificate),
                Some(key) => setup.otlp_identity(certificate, &Secret::from(key)),
            };
            let error = setup.start(&telemetry).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(!format!("{error:?}").contains("key-7"), "{error:?}");
        }
    }
}

#[test]
fn a_debug_text_has_no_certificate_and_no_key() {
    let setup = Setup::new()
        .otlp_certificate("trusted-7")
        .otlp_identity("own-7", &Secret::from("key-7"));
    let plan = setup.plan(&settings(&[SAFE])).unwrap();
    let text = format!("{plan:?}");
    assert!(text.contains("has_own_trust: true"), "{text}");
    assert!(text.contains("has_identity: true"), "{text}");
    for part in ["-7", "116, 114, 117"] {
        assert!(!text.contains(part), "{text}");
    }
}
