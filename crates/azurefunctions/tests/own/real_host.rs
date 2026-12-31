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

/// The status of a run when `is_ready` says so.
async fn until(run: &Value, is_ready: impl Fn(&Value) -> bool) -> Value {
    let path = path_of(&run["statusQueryGetUri"]);
    let work = async {
        loop {
            let (status, body) = send("GET", &path, "").await;
            assert_eq!(status, 200, "{body}");
            if is_ready(&body) {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(90), work)
        .await
        .unwrap()
}

/// The part of an address after the server.
fn path_of(url: &Value) -> String {
    let url = url.as_str().unwrap();
    let (_, path) = url.split_once("/api/").unwrap();
    format!("/api/{path}")
}

/// The question comes from a workflow inside of the one with the routes. After the answer, an agent writes about it.
#[tokio::test]
#[ignore = "needs a Functions host with the example; set FUNCTIONS_HOST_URL"]
async fn a_workflow_asks_a_person_in_a_real_host() {
    let expense = json!({"what": "train ä", "amount": 120});
    let id = uuid::Uuid::new_v4().simple().to_string();
    let start = format!("/api/workflow/expense/run?runId={id}");
    let (status, run) = send("POST", &start, &expense.to_string()).await;
    assert_eq!(status, 202, "{run}");
    assert_eq!(run["instanceId"], id);
    let (status, again) = send("POST", &start, &expense.to_string()).await;
    assert_eq!(status, 409, "{again}");

    let is_open = |body: &Value| body["pendingHumanInputRequests"].is_array();
    let waiting = until(&run, is_open).await;
    let question = &waiting["pendingHumanInputRequests"][0];
    assert_eq!(question["requestData"], expense);
    let respond = path_of(&question["respondUrl"]);

    let (status, body) = send("POST", &respond, "{ no json").await;
    assert_eq!(status, 400, "{body}");
    // An answer of another form changes nothing.
    let (status, body) = send("POST", &respond, r#"{"approved":"maybe"}"#).await;
    assert_eq!(status, 200, "{body}");
    let answer = json!({"approved": true, "why": "ok"}).to_string();
    let (status, body) = send("POST", &respond, &answer).await;
    assert_eq!(status, 200, "{body}");

    let done = until(&run, |body| body["runtimeStatus"] != "Running").await;
    assert_eq!(done["runtimeStatus"], "Completed", "{done}");
    assert!(
        done["output"]
            .to_string()
            .contains("1: train ä is approved: ok"),
        "{done}"
    );
    let (status, body) = send("POST", &respond, &answer).await;
    assert_eq!(status, 409, "{body}");
    // The id stays in use after the end.
    let (status, body) = send("POST", &start, &expense.to_string()).await;
    assert_eq!(status, 409, "{body}");
    let other = run["statusQueryGetUri"]
        .as_str()
        .unwrap()
        .replace(&id, "unknown");
    let (status, body) = send("GET", &path_of(&json!(other)), "").await;
    assert_eq!(status, 404, "{body}");
}

/// The caller waits, and nobody has to decide.
#[tokio::test]
#[ignore = "needs a Functions host with the example; set FUNCTIONS_HOST_URL"]
async fn a_caller_waits_for_a_workflow_in_a_real_host() {
    let expense = json!({"what": "pens", "amount": 3}).to_string();
    let start = "/api/workflow/expense/run?waitForResponse=true&timeoutSeconds=60";
    let (status, run) = send("POST", start, &expense).await;
    assert_eq!(status, 200, "{run}");
    assert!(
        run["output"].to_string().contains("1: pens is approved."),
        "{run}"
    );
}

/// The host fails a run with a status of more than 16 KB. A question can be larger: then the status says so, and the run goes on.
#[tokio::test]
#[ignore = "needs a Functions host with the example; set FUNCTIONS_HOST_URL"]
async fn a_large_question_reaches_a_person_in_a_real_host() {
    let expense = json!({"what": "x".repeat(40_000), "amount": 120});
    let start = "/api/workflow/expense/run";
    let (status, run) = send("POST", start, &expense.to_string()).await;
    assert_eq!(status, 202, "{run}");
    let is_ready = |body: &Value| {
        body["pendingHumanInputRequests"].is_array() || body["runtimeStatus"] == "Failed"
    };
    let waiting = until(&run, is_ready).await;
    let question = &waiting["pendingHumanInputRequests"][0];
    assert!(question["requestData"]["note"].is_string(), "{waiting}");
    let respond = path_of(&question["respondUrl"]);
    let answer = json!({"approved": false, "why": "too long"}).to_string();
    let (status, body) = send("POST", &respond, &answer).await;
    assert_eq!(status, 200, "{body}");
    let done = until(&run, |body| body["runtimeStatus"] != "Running").await;
    assert_eq!(done["runtimeStatus"], "Completed");
    let output = done["output"].to_string();
    assert!(output.contains("xxx is refused: too long"));
}
