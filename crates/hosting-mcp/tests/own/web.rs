//! The server over HTTP.

use std::time::Duration;

use agent_framework_core::types::Content;
use agent_framework_hosting::web::{OwnerRule, WebLimits};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_mcp::{AgentMcpServer, AgentMcpTool, McpHosts, McpOwnerRule};
use agent_framework_testkit::{Act, ScriptedAgent, agent_update, in_time};
use axum::Router;
use axum::body::{Body, to_bytes};
use http::Request;
use serde_json::{Value, json};
use tower_service::Service as _;

fn site(agent: &ScriptedAgent) -> Router {
    let tool = AgentMcpTool::builder(AgentState::new(agent.clone()))
        .name("a")
        .parameter("chat", json!({"type": "string"}))
        .session_parameter("chat")
        .build()
        .unwrap();
    // The router brings its own rule. Nothing of this one is left.
    let everybody = McpOwnerRule::new(|_| Owner::new("everybody").ok());
    let server = AgentMcpServer::new([tool], everybody).unwrap();
    let rule = OwnerRule::new(|request| {
        let name = request.headers.get("x-user")?.to_str().ok()?;
        Owner::new(name).ok()
    });
    let limits = WebLimits {
        body: 2000,
        ..WebLimits::default()
    };
    let hosts = McpHosts::names(["agents.example.com"]).pages(["https://app.example.com:443"]);
    server.router(rule, hosts, limits)
}

/// A call of the tool with these headers over the usual ones.
fn asking(headers: &[(&str, &str)], task: &str) -> Request<Body> {
    let call = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": "a", "arguments": {"task": task, "chat": "c"}},
    });
    let usual = [
        ("host", "agents.example.com"),
        ("content-type", "application/json"),
        ("accept", "application/json, text/event-stream"),
        ("mcp-protocol-version", "2025-11-25"),
        ("x-user", "ana"),
    ];
    let mut request = Request::post("/")
        .body(Body::from(call.to_string()))
        .unwrap();
    for (name, value) in usual.iter().chain(headers) {
        let name: http::HeaderName = name.parse().unwrap();
        request.headers_mut().insert(name, value.parse().unwrap());
    }
    request
}

async fn send(site: &Router, request: Request<Body>) -> (u16, String) {
    in_time(async {
        let answer = site.clone().call(request).await.unwrap();
        let status = answer.status().as_u16();
        let body = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    })
    .await
}

#[tokio::test]
async fn a_call_runs_for_its_owner() {
    let agent = ScriptedAgent::saying("ok");
    let site = site(&agent);

    for person in ["ana", "ben", "ana"] {
        let (status, body) = send(&site, asking(&[("x-user", person)], "hello")).await;
        assert_eq!(status, 200, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["result"]["content"][0]["text"], "ok");
    }

    let requests = agent.requests();
    let ids = requests
        .iter()
        .map(|run| run.session.as_ref().unwrap().id());
    let ids: Vec<_> = ids.collect();
    assert_eq!(ids[0], ids[2]);
    assert_ne!(ids[0], ids[1]);
}

#[tokio::test]
async fn a_request_that_is_not_for_the_agent_never_reaches_it() {
    let agent = ScriptedAgent::saying("ok");
    let site = site(&agent);
    let long = "x".repeat(3000);

    let cases = [
        (asking(&[("x-user", "")], "hello"), 401),
        (asking(&[("host", "evil.example.com")], "hello"), 403),
        (
            asking(&[("origin", "https://evil.example.com")], "hello"),
            403,
        ),
        (asking(&[], &long), 413),
    ];
    for (request, expected) in cases {
        let (status, body) = send(&site, request).await;
        assert_eq!(status, expected, "{body}");
    }
    assert!(agent.requests().is_empty());

    let page = asking(&[("origin", "https://app.example.com")], "hello");
    assert_eq!(send(&site, page).await.0, 200);
}

#[tokio::test]
async fn a_closed_connection_stops_the_run() {
    let agent = ScriptedAgent::new(Act::Endless(Box::new(agent_update(
        Some("m"),
        vec![Content::text("a")],
    ))));
    let mut site = site(&agent);

    let answer = site.call(asking(&[], "hello"));
    let left = tokio::time::timeout(Duration::from_millis(100), answer).await;

    assert!(left.is_err(), "the run has no end");
    assert_eq!(agent.requests().len(), 1);
    in_time(agent.until_open(0)).await;
}
