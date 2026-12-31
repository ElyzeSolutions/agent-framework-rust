//! The server for the Functions host.

use std::time::Duration;

use agent_framework_testkit::in_time;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use crate::host::{Echo, app};

/// Sends one request and gives the whole answer.
async fn send(port: u16, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let length = body.len();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

#[tokio::test]
async fn the_server_answers_until_it_is_stopped() {
    let app = app([Echo::named("writer")]).into_handler().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let stop = async { drop(stopped.await) };
        app.serve(listener, stop).await
    });
    let call = json!({
        "Data": {"req": {"Url": "http://localhost/api/health", "Method": "GET"}}, "Metadata": {},
    });

    let answer = in_time(send(port, "POST", "/health_check", &call.to_string())).await;
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["Outputs"]["res"]["statusCode"], "200");
    let health = body["Outputs"]["res"]["body"].as_str().unwrap();
    assert!(health.contains("healthy"), "{health}");

    let answer = in_time(send(port, "GET", "/", "")).await;
    assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");

    stop.send(()).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(10), server).await;
    ended.unwrap().unwrap().unwrap();
}
