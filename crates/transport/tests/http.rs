//! The ready transport against a small server on this machine.
#![cfg(test)]

use std::error::Error as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_transport::{
    CallInfo, HttpTransport, Transport, TransportErrorKind, TransportRequest, TransportResponse,
};
use futures_util::StreamExt;
use http::{Method, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const LIMIT: Duration = Duration::from_secs(20);

/// Answers one request with these parts, and gives the text of the request back.
async fn serve(parts: Vec<(&'static str, Duration)>) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_request(&mut socket).await;
        for (part, pause) in parts {
            tokio::time::sleep(pause).await;
            if socket.write_all(part.as_bytes()).await.is_err() {
                break;
            }
        }
        request
    });
    (address, server)
}

async fn read_request(socket: &mut TcpStream) -> String {
    let mut text = String::new();
    let mut buffer = [0; 4096];
    loop {
        let read = socket.read(&mut buffer).await.unwrap();
        text.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
        if read == 0 || text.ends_with("the body") {
            return text;
        }
    }
}

fn request(call: impl FnOnce(&mut CallInfo)) -> TransportRequest {
    let mut request = TransportRequest::new(Method::POST, "responses", "the body");
    call(&mut request.call);
    request
}

async fn send(transport: &HttpTransport, request: TransportRequest) -> TransportResponse {
    tokio::time::timeout(LIMIT, transport.send(request))
        .await
        .unwrap()
        .unwrap()
}

/// Each client of a service over HTTP makes its errors from this one, and some services have the key in the address.
#[tokio::test]
async fn an_error_shows_no_key_of_the_address() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let place = listener.local_addr().unwrap();
    let transport = HttpTransport::new(&format!("http://user:secret@{place}/secret/")).unwrap();
    let request = || TransportRequest::new(Method::POST, "models?key=secret", "the body");
    let cut = tokio::spawn(async move { listener.accept().await.map(drop) });
    let broken = transport.send(request()).await.err().unwrap();
    cut.await.unwrap().unwrap();
    let closed = transport.send(request()).await.err().unwrap();
    for error in [broken, closed] {
        let source = error.source().unwrap();
        let shown = format!("{error} {error:?} {source} {source:?}");
        assert!(!shown.contains("secret"), "{shown}");
    }
}

#[tokio::test]
async fn sends_the_body_and_the_token_below_the_address() {
    let (address, server) = serve(vec![(
        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok",
        Duration::ZERO,
    )])
    .await;
    let token: Arc<str> = Arc::from("secret");
    let transport = HttpTransport::new(&address).unwrap().with_token(token);
    let answer = send(&transport, request(|_| {})).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.body.read(10).await.unwrap(), "ok");
    let sent = server.await.unwrap();
    assert!(sent.starts_with("POST /v1/responses HTTP/1.1"), "{sent}");
    assert!(sent.contains("authorization: Bearer secret"), "{sent}");
    assert!(sent.ends_with("\r\n\r\nthe body"), "{sent}");
}

#[tokio::test]
async fn a_refusal_of_the_service_is_an_answer() {
    let head = "HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: 4\r\n\r\nwait";
    let (address, _server) = serve(vec![(head, Duration::ZERO)]).await;
    let answer = send(&HttpTransport::new(&address).unwrap(), request(|_| {})).await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(answer.headers["retry-after"], "7");
    assert_eq!(answer.body.read(10).await.unwrap(), "wait");
}

#[tokio::test]
async fn parts_arrive_before_the_body_is_complete() {
    let (address, _server) = serve(vec![
        (
            "HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\none",
            Duration::ZERO,
        ),
        ("two", Duration::from_secs(60)),
    ])
    .await;
    let mut answer = send(&HttpTransport::new(&address).unwrap(), request(|_| {})).await;
    let first = tokio::time::timeout(LIMIT, answer.body.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(first, "one");
}

#[tokio::test]
async fn a_silent_stream_ends_with_a_time_limit() {
    let (address, _server) = serve(vec![
        (
            "HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\none",
            Duration::ZERO,
        ),
        ("two", Duration::from_secs(60)),
    ])
    .await;
    let request = request(|call| {
        call.streamed = true;
        call.idle_timeout = Some(Duration::from_millis(200));
    });
    let mut answer = send(&HttpTransport::new(&address).unwrap(), request).await;
    assert_eq!(answer.body.next().await.unwrap().unwrap(), "one");
    let error = answer.body.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::TimedOut);
    assert!(answer.body.next().await.is_none());
}

#[tokio::test]
async fn nothing_starts_after_the_deadline() {
    let transport = HttpTransport::new("http://127.0.0.1:9").unwrap();
    let late = request(|call| call.deadline = Some(Instant::now()));
    let error = transport.send(late).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::TimedOut);
    let error = transport.send(request(|_| {})).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Connect);
}

#[tokio::test]
async fn a_long_answer_is_refused() {
    let head = "HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\nonetwo";
    let (address, _server) = serve(vec![(head, Duration::ZERO)]).await;
    let answer = send(&HttpTransport::new(&address).unwrap(), request(|_| {})).await;
    let error = answer.body.read(5).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::TooLong);
}

/// A service that says nothing must not hold a program, also when it does not ask for a stream.
#[tokio::test]
async fn a_silent_answer_ends_with_a_time_limit() {
    let whole = || request(|call| call.idle_timeout = Some(Duration::from_millis(200)));
    let silent = Duration::from_secs(60);
    let (address, _server) = serve(vec![("HTTP/1.1 200 OK\r\n\r\n", silent)]).await;
    let transport = HttpTransport::new(&address).unwrap();
    let sent = tokio::time::timeout(LIMIT, transport.send(whole())).await;
    assert_eq!(
        sent.unwrap().unwrap_err().kind(),
        TransportErrorKind::TimedOut
    );
    let head = "HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\none";
    let (address, _server) = serve(vec![(head, Duration::ZERO), ("two", silent)]).await;
    let answer = send(&HttpTransport::new(&address).unwrap(), whole()).await;
    let error = tokio::time::timeout(LIMIT, answer.body.read(10)).await;
    assert_eq!(
        error.unwrap().unwrap_err().kind(),
        TransportErrorKind::TimedOut
    );
}
