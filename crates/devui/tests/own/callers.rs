//! Requests of pages and programs that must not use the server.

use agent_framework_core::{Environment, StopToken};
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::{ActingAgent, Logs, in_time};
use axum::body::Body;
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use crate::site::{Reply, Site, request};

const TOKEN: &str = "s3cret";

/// Asks for a run with these headers. It says how the server answered and how often the agent ran.
async fn asked(devui: DevUi, headers: &[(&str, &str)]) -> (Reply, usize) {
    let agent = ActingAgent::saying("hi");
    let site = Site::new(devui.entity(Entity::agent(agent.clone()).id("agent")));
    let mut request = request("POST", "/v1/responses").header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let order = json!({ "metadata": { "entity_id": "agent" }, "input": "hello" });
    let reply = site.send(request.body(order.to_string().into()).unwrap());
    (reply.await, agent.requests().len())
}

#[tokio::test]
async fn no_form_of_a_foreign_origin_starts_a_run() {
    let bad: [&[(&str, &str)]; 8] = [
        &[("origin", "null")],
        &[("origin", "")],
        &[("origin", "http://127.0.0.1:9999")],
        &[("origin", "https://127.0.0.1")],
        &[("origin", "http://127.0.0.1.evil.example")],
        &[("origin", "http://127.0.0.1@evil.example")],
        &[
            ("origin", "http://127.0.0.1"),
            ("origin", "http://evil.example"),
        ],
        &[
            ("origin", "http://127.0.0.1"),
            ("sec-fetch-site", "cross-site"),
        ],
    ];
    for headers in bad {
        let (reply, runs) = asked(DevUi::new(), headers).await;
        assert_eq!((reply.status, runs), (403, 0), "{headers:?}");
    }
    let (reply, runs) = asked(DevUi::new(), &[("origin", "http://127.0.0.1")]).await;
    assert_eq!((reply.status, runs), (200, 1));
}

#[tokio::test]
async fn only_a_page_of_the_list_may_read_the_answers() {
    let devui = || DevUi::new().origins(["http://localhost:5173"]);
    let page = [
        ("origin", "http://localhost:5173"),
        ("sec-fetch-site", "cross-site"),
    ];
    let (reply, runs) = asked(devui(), &page).await;
    assert_eq!((reply.status, runs), (200, 1));
    let allowed = reply.header("access-control-allow-origin");
    assert_eq!(allowed, Some("http://localhost:5173"));
    let (reply, runs) = asked(devui(), &[("origin", "http://localhost:5174")]).await;
    assert_eq!((reply.status, runs), (403, 0));
    assert_eq!(reply.header("access-control-allow-origin"), None);
}

/// Each header counts, so a second one cannot hide behind a good one.
#[tokio::test]
async fn a_second_host_header_does_not_help() {
    let (reply, runs) = asked(DevUi::new(), &[("host", "evil.example")]).await;
    assert_eq!((reply.status, runs), (400, 0));
}

#[tokio::test]
async fn a_body_that_is_too_large_or_no_json_is_refused() {
    let site = Site::new(DevUi::new());
    let send = async |kind: &str, body: String| {
        let request = request("POST", "/v1/responses").header("content-type", kind);
        site.send(request.body(Body::from(body)).unwrap())
            .await
            .status
    };
    let large = format!("\"{}\"", "x".repeat(21 * 1024 * 1024));
    assert_eq!(send("application/json", large).await, 413);
    assert!((400..500).contains(&send("application/json", "{".to_owned()).await));
    let deep = "[".repeat(100_000);
    assert!((400..500).contains(&send("application/json", deep).await));
}

/// A real connection, because only there the server knows the address of the caller.
#[tokio::test]
async fn a_server_listens_answers_and_ends() {
    let logs = Logs::start();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let devui = DevUi::new().port(address.port()).token(TOKEN);
    let server = devui.environment(Environment::empty()).build().unwrap();
    let stop = StopToken::new();
    let talk = async {
        let mut answers = Vec::new();
        for token in [TOKEN, "wrong"] {
            let mut connection = TcpStream::connect(address).await.unwrap();
            let request = format!(
                "GET /v1/entities HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
            );
            connection.write_all(request.as_bytes()).await.unwrap();
            let mut answer = String::new();
            connection.read_to_string(&mut answer).await.unwrap();
            answers.push(answer);
        }
        stop.stop("the test ends");
        answers
    };
    let (served, answers) =
        in_time(async { tokio::join!(server.serve_on(listener, stop.clone()), talk) }).await;
    served.unwrap();
    assert!(answers[0].starts_with("HTTP/1.1 200"), "{}", answers[0]);
    assert!(answers[1].starts_with("HTTP/1.1 401"), "{}", answers[1]);
    assert!(!logs.texts().join("\n").contains(TOKEN));
}
