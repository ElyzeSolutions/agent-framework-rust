//! Requests with HTTP.

use std::fmt::{Debug, Write as _};
use std::io::Read as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_exporters::{Compression, Protocol, Setup};
use agent_framework_testkit::in_another_process;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::read::{GzDecoder, ZlibDecoder};
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use prost::Message as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt as _};

use super::{OTHER_SERVICE, settings, start, work};

/// Takes one request and answers with this head. Gives the head of the request.
async fn serve(listener: TcpListener, answer: String) -> String {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut seen = Vec::new();
    let mut part = [0; 4096];
    while !seen.windows(4).any(|end| end == b"\r\n\r\n") {
        let count = stream.read(&mut part).await.unwrap();
        assert_ne!(count, 0);
        seen.extend_from_slice(&part[..count]);
    }
    stream.write_all(answer.as_bytes()).await.unwrap();
    String::from_utf8_lossy(&seen).to_lowercase()
}

#[tokio::test]
async fn headers_do_not_follow_to_another_address() {
    let first = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let second = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", first.local_addr().unwrap());
    let other = second.local_addr().unwrap();
    let answer = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{other}/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    );
    let server = tokio::spawn(serve(first, answer));
    let exporters = start(
        Setup::new()
            .otlp_endpoint(address)
            .otlp_protocol(Protocol::Http)
            .otlp_headers([("x-api-key", "secret")])
            .otlp_compression(Compression::Gzip),
    );
    work(&exporters);
    let error = exporters.flush().await.unwrap_err();
    assert!(!format!("{error:?}").contains("secret"));
    let head = server.await.unwrap();
    assert!(head.contains("x-api-key: secret"), "{head}");
    assert!(head.contains("content-encoding: gzip"), "{head}");
    let nobody = tokio::time::timeout(Duration::from_millis(300), second.accept()).await;
    assert!(nobody.is_err());
}

/// Keeps the log lines of all threads: the library works on one of its own.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<String>>);

impl<S: Subscriber> Layer<S> for Log {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        struct Values<'a>(&'a mut String);
        impl Visit for Values<'_> {
            fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
                write!(self.0, "{field}={value:?} ").unwrap();
            }
        }
        event.record(&mut Values(&mut self.0.lock().unwrap()));
    }
}

/// The library writes the address and the error of each request that fails into the log.
#[tokio::test]
async fn an_address_shows_no_key_in_the_log() {
    if !in_another_process("http::an_address_shows_no_key_in_the_log", &[]) {
        return;
    }
    let log = Log::default();
    let everything = tracing_subscriber::registry().with(log.clone());
    tracing::subscriber::set_global_default(everything).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let place = listener.local_addr().unwrap();
    let address =
        format!("http://user-secret:user-secret@{place}/path-secret/v1/traces?key=query-secret");
    let variable = [("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", &*address)];
    let setup = || Setup::new().otlp_protocol(Protocol::Http);
    let plan = setup().plan(&settings(&variable)).unwrap();
    let telemetry = Telemetry::new(&settings(&variable)).unwrap();
    let exporters = setup().start(&telemetry).unwrap();

    // The service gets the whole address, and the user as a header.
    let answer = "HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    let server = tokio::spawn(serve(listener, answer.to_owned()));
    work(&exporters);
    let refused = exporters.flush().await.unwrap_err();
    let head = server.await.unwrap();
    assert!(
        head.starts_with("post /path-secret/v1/traces?key=query-secret "),
        "{head}"
    );
    let login = STANDARD.encode("user-secret:user-secret").to_lowercase();
    assert!(
        head.contains(&format!("authorization: basic {login}")),
        "{head}"
    );

    // Nobody listens there any more.
    work(&exporters);
    let closed = exporters.flush().await.unwrap_err();
    let log = log.0.lock().unwrap().clone();
    let shown = format!("{log} {refused:?} {closed:?} {plan:?} {exporters:?}");
    for secret in ["user-secret", "path-secret", "query-secret", &login] {
        assert!(!shown.contains(secret), "{secret}: {shown}");
    }
    assert!(
        log.contains("HttpClient.StatusError") && log.contains("HttpClient.NetworkError"),
        "{log}"
    );
    assert!(log.contains(&place.to_string()), "{log}");
}

/// The runtime has one thread. A service that does not answer must not block it, and the end comes after the limit.
#[tokio::test]
async fn a_silent_service_does_not_block_the_program() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let exporters = start(
        Setup::new()
            .otlp_endpoint(address)
            .otlp_protocol(Protocol::Http)
            .otlp_timeout(Duration::from_millis(200)),
    );
    work(&exporters);
    let mut ticks = 0;
    let shutdown = exporters.shutdown();
    tokio::pin!(shutdown);
    let limit = tokio::time::sleep(Duration::from_secs(30));
    tokio::pin!(limit);
    loop {
        tokio::select! {
            result = &mut shutdown => {
                result.unwrap_err();
                break;
            }
            () = tokio::time::sleep(Duration::from_millis(10)) => ticks += 1,
            () = &mut limit => panic!("the end never came"),
        }
    }
    assert!(ticks > 3, "{ticks}");
}

/// Takes requests until the one with spans comes. Gives its head and its body.
async fn spans(listener: TcpListener) -> (String, Vec<u8>) {
    loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut seen = Vec::new();
        let (head, body) = loop {
            let mut part = [0; 4096];
            let count = stream.read(&mut part).await.unwrap();
            assert_ne!(count, 0);
            seen.extend_from_slice(&part[..count]);
            let Some(end) = seen.windows(4).position(|end| end == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&seen[..end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "));
            let length: usize = length.unwrap().parse().unwrap();
            if seen.len() == end + 4 + length {
                break (head, seen.split_off(end + 4));
            }
        };
        let answer = "HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        stream.write_all(answer.as_bytes()).await.unwrap();
        if head.starts_with("post /v1/traces") {
            return (head, body);
        }
    }
}

/// What the program says wins over the variable, also when it says "none".
#[tokio::test]
async fn a_body_has_the_compression_of_the_program() {
    if !in_another_process(
        "http::a_body_has_the_compression_of_the_program",
        &OTHER_SERVICE,
    ) {
        return;
    }
    for (compression, name) in [
        (Compression::None, None),
        (Compression::Gzip, Some("gzip")),
        (Compression::Deflate, Some("deflate")),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(spans(listener));
        let setup = Setup::new()
            .otlp_endpoint(address)
            .otlp_protocol(Protocol::Http)
            .otlp_compression(compression);
        let exporters = start(setup);
        work(&exporters);
        let limit = Duration::from_secs(30);
        let _ = tokio::time::timeout(limit, exporters.flush())
            .await
            .unwrap();
        let (head, body) = tokio::time::timeout(limit, server).await.unwrap().unwrap();
        let told = head
            .lines()
            .find_map(|line| line.strip_prefix("content-encoding: "));
        assert_eq!(told, name);
        assert!(
            !head.contains("env-secret") && !head.contains("x-env"),
            "{head}"
        );
        let mut plain = Vec::new();
        match compression {
            Compression::Gzip => GzDecoder::new(&body[..]).read_to_end(&mut plain).unwrap(),
            Compression::Deflate => ZlibDecoder::new(&body[..]).read_to_end(&mut plain).unwrap(),
            Compression::None => {
                plain.extend_from_slice(&body);
                body.len()
            }
            other => panic!("{other:?} is new"),
        };
        let request = ExportTraceServiceRequest::decode(&plain[..]).unwrap();
        assert_eq!(request.resource_spans.len(), 1);
    }
}
