//! Requests with HTTP.

use std::time::Duration;

use agent_framework_exporters::{Compression, Protocol, Setup};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::{start, work};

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
