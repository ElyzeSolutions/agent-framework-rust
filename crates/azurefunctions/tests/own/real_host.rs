//! The example `functions_app` in a real Functions host.
//!
//! `FUNCTIONS_HOST_URL` has the address of the host, for example `http://127.0.0.1:7071`. `DTS_EMULATOR_PORT` has the port of the
//! emulator of the scheduler that the host uses, with the hub `default`.

use std::time::Duration;

use agent_framework_durable::backend::RunStart;
use agent_framework_durable::{Backend, Scheduler};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// One request over HTTP 1.0, so that the answer ends with the connection.
async fn send(method: &str, path: &str, body: &str) -> (u16, Value) {
    let host = std::env::var("FUNCTIONS_HOST_URL").unwrap();
    let host = host.trim_start_matches("http://").trim_end_matches('/');
    let work = async {
        let mut stream = TcpStream::connect(host).await.unwrap();
        let length = body.len();
        let request = format!(
            "{method} {path} HTTP/1.0\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {length}\r\n\r\n{body}"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    };
    let answer = tokio::time::timeout(Duration::from_secs(90), work)
        .await
        .unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let body = serde_json::from_str(body).unwrap_or_else(|_| body.into());
    (status, body)
}

async fn ask(question: &Value) -> (u16, Value) {
    send("POST", "/api/agents/Counter/run", &question.to_string()).await
}

#[tokio::test]
#[ignore = "needs a Functions host with the example; set FUNCTIONS_HOST_URL"]
async fn a_conversation_goes_on_in_a_real_host() {
    let (status, health) = send("GET", "/api/health", "").await;
    assert_eq!(status, 200, "{health}");
    assert_eq!(health["agents"][0]["name"], "Counter");

    let (status, first) = ask(&json!({"message": "one ä"})).await;
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["response"], "1: one ä");
    let session = &first["sessionId"];
    let (status, second) = ask(&json!({"message": "two", "sessionId": session})).await;
    assert_eq!(status, 200, "{second}");
    // The question and the answer of the first turn are there.
    assert_eq!(second["response"], "3: two");

    let (status, wrong) = ask(&json!({"message": " "})).await;
    assert_eq!(status, 400);
    assert_eq!(wrong["error"], "Message is required");
}

/// The caller does not wait, and gets the answer later with the same name of the request.
#[tokio::test]
#[ignore = "needs a Functions host with the example; set FUNCTIONS_HOST_URL"]
async fn a_repeated_request_runs_once_in_a_real_host() {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let mut question = json!({
        "message": "one", "sessionId": id, "correlationId": id, "waitForResponse": false,
    });
    let (status, body) = ask(&question).await;
    assert_eq!(status, 202, "{body}");
    question["waitForResponse"] = true.into();

    for _ in 0..2 {
        let (status, body) = ask(&question).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["response"], "1: one");
    }
}

#[tokio::test]
#[ignore = "needs a Functions host with the example; set FUNCTIONS_HOST_URL"]
async fn an_agent_is_a_tool_in_a_real_host() {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "Counter", "arguments": {"query": "hello"}},
    });

    let (status, events) = send("POST", "/runtime/webhooks/mcp", &call.to_string()).await;

    assert_eq!(status, 200, "{events}");
    let mut lines = events.as_str().unwrap().lines();
    let data = lines.find_map(|line| line.strip_prefix("data: ")).unwrap();
    let answer: Value = serde_json::from_str(data).unwrap();
    assert_eq!(answer["result"]["content"][0]["text"], "1: hello");
}

#[tokio::test]
#[ignore = "needs a Functions host with the example and an emulator; set DTS_EMULATOR_PORT"]
async fn an_orchestration_asks_an_agent_in_a_real_host() {
    let port = std::env::var("DTS_EMULATOR_PORT").unwrap().parse().unwrap();
    let scheduler = Scheduler::emulator(port, "default").await.unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let start = RunStart::new(id.as_str(), "ask_twice", Some(json!("go")));
    scheduler.start(start).await.unwrap();

    let work = async {
        loop {
            if let Some(state) = scheduler.run(&id).await.unwrap()
                && state.phase.is_final()
            {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let state = tokio::time::timeout(Duration::from_secs(90), work)
        .await
        .unwrap();

    assert_eq!(state.output, Some(json!(["1: go", "3: 1: go"])));
}
