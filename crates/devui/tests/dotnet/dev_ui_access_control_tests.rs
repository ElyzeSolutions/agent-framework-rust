//! Who may use the server. A foreign `Host` gets the status 400 as in Python, and not 403 as in .NET.

use std::net::SocketAddr;

use agent_framework_core::Environment;
use agent_framework_devui::DevUi;
use agent_framework_testkit::ActingAgent;
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::middleware::{Next, from_fn};
use axum::routing::{get, post};
use http::header::{HeaderName, HeaderValue};
use serde_json::json;

use crate::site::{Reply, Site, request, send};

const TOKEN: &str = "secret-token";
const FAR: &str = "192.0.2.1:4711";

fn devui() -> DevUi {
    DevUi::new().agent(ActingAgent::saying("yes").with_info(|info| info.id = "agent-name".into()))
}

fn read(path: &str) -> http::request::Builder {
    request("GET", path)
}

fn empty(request: http::request::Builder) -> Request {
    request.body(Body::empty()).unwrap()
}

/// The start of a run, as a browser sends it.
fn order(headers: &[(&str, &str)]) -> Request {
    let mut asked = Request::builder().method("POST").uri("/v1/responses");
    asked = asked.header("content-type", "application/json");
    if !headers.iter().any(|(name, _)| *name == "host") {
        asked = asked.header("host", "localhost");
    }
    for (name, value) in headers {
        asked = asked.header(*name, *value);
    }
    let body = json!({ "metadata": { "entity_id": "agent-name" }, "input": "go" });
    asked.body(body.to_string().into()).unwrap()
}

/// The answer, and how often the agent worked.
async fn ordered(headers: &[(&str, &str)]) -> (Reply, usize) {
    let agent = ActingAgent::saying("yes").with_info(|info| info.id = "agent-name".into());
    let entity = agent_framework_devui::Entity::agent(agent.clone()).id("agent-name");
    let site = Site::new(DevUi::new().entity(entity));
    let reply = site.send(order(headers)).await;
    (reply, agent.requests().len())
}

fn from(caller: &str, mut request: Request) -> Request {
    let caller: SocketAddr = caller.parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(caller));
    request
}

#[tokio::test]
async fn non_loopback_request_returns_forbidden_by_default_async() {
    let site = Site::new(devui());
    let far = site.send(from(FAR, empty(read("/v1/entities")))).await;
    assert_eq!(far.status, 403);
    for near in ["127.0.0.1:4711", "[::1]:4711", "[::ffff:127.0.0.1]:4711"] {
        let near = site.send(from(near, empty(read("/v1/entities")))).await;
        assert_eq!(near.status, 200);
    }
}

#[tokio::test]
async fn non_loopback_request_is_allowed_when_allow_remote_access_async() {
    let site = Site::strict(devui().host("0.0.0.0").token(TOKEN));
    let asked = read("/v1/entities").header("authorization", format!("Bearer {TOKEN}"));
    let reply = site.send(from(FAR, empty(asked))).await;
    assert_eq!(reply.status, 200);
}

#[tokio::test]
async fn environment_variable_token_is_enforced_when_auth_token_not_configured_async() {
    let environment = Environment::empty().with("DEVUI_AUTH_TOKEN", "env-token");
    let server = devui().environment(environment).build().unwrap();
    let missing = send(&server.router(), empty(read("/v1/entities"))).await;
    assert_eq!(missing.status, 401);
    let asked = read("/v1/entities").header("authorization", "Bearer env-token");
    let accepted = send(&server.router(), empty(asked)).await;
    assert_eq!(accepted.status, 200);
}

#[tokio::test]
async fn standard_responses_route_with_foreign_host_returns_forbidden_async() {
    let (reply, runs) = ordered(&[("host", "attacker.example")]).await;
    assert_eq!((reply.status, runs), (400, 0));
}

#[tokio::test]
async fn standard_responses_route_with_loopback_host_succeeds_async() {
    for host in ["localhost", "127.0.0.1", "[::1]"] {
        let (reply, runs) = ordered(&[("host", host)]).await;
        assert_eq!((reply.status, runs), (200, 1), "{host}");
    }
}

#[tokio::test]
async fn standard_responses_route_with_foreign_origin_returns_forbidden_before_handler_async() {
    for origin in [
        "https://attacker.example",
        "null",
        "http://localhost.attacker.example",
        "http://localhost:8081",
        "http://attacker@localhost",
    ] {
        let (reply, runs) = ordered(&[("origin", origin)]).await;
        assert_eq!((reply.status, runs), (403, 0), "{origin}");
    }
}

#[tokio::test]
async fn standard_responses_route_with_cross_site_fetch_metadata_returns_forbidden_async() {
    let (reply, runs) = ordered(&[("sec-fetch-site", "cross-site")]).await;
    assert_eq!((reply.status, runs), (403, 0));
}

#[tokio::test]
async fn standard_responses_route_with_matching_origin_succeeds_async() {
    let (reply, runs) = ordered(&[("origin", "http://localhost")]).await;
    assert_eq!((reply.status, runs), (200, 1));
}

#[tokio::test]
async fn standard_responses_route_without_browser_headers_succeeds_async() {
    let (reply, runs) = ordered(&[]).await;
    assert_eq!((reply.status, runs), (200, 1));
}

#[tokio::test]
async fn standard_conversations_descendant_route_with_foreign_host_returns_forbidden_async() {
    let site = Site::new(devui());
    let path = format!("/v1/conversations/{}", site.conversation().await);
    let foreign = Request::get(&path).header("host", "attacker.example");
    assert_eq!(site.send(empty(foreign)).await.status, 400);
    assert_eq!(site.get(&path).await.status, 200);
}

/// The files of the screen need no token, as in Python: the browser loads them before a person can type it.
#[tokio::test]
async fn dev_ui_route_with_configured_token_requires_bearer_header_async() {
    let site = Site::strict(devui().host("0.0.0.0").token(TOKEN));
    let reply = site.get("/v1/entities").await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.header("www-authenticate"), Some("Bearer"));
    assert_eq!(site.get("/devui/").await.status, 200);
}

/// The browser asks before it sends the token. Only a page that the program named gets a yes.
#[tokio::test]
async fn standard_responses_preflight_with_configured_token_reaches_handler_async() {
    let page = "https://frontend.example";
    let site = Site::strict(devui().token(TOKEN).origins([page]));
    for (origin, status) in [(page, 204), ("https://attacker.example", 400)] {
        let asked = request("OPTIONS", "/v1/responses")
            .header("origin", origin)
            .header("access-control-request-method", "POST");
        let reply = site.send(empty(asked)).await;
        assert_eq!(reply.status, status, "{origin}");
        assert_eq!(reply.header("www-authenticate"), None);
    }
}

/// A program with a server of its own, in which the screen has the address `/agent`.
fn program(site: &Site) -> Router {
    Router::new()
        .route("/agent/v1/responses-other", post(|| async { "own" }))
        .route("/application", post(|| async { "own" }))
        .route("/other", get(|| async { "own" }))
        .nest("/agent", site.router())
}

#[tokio::test]
async fn path_base_standard_responses_descendant_route_with_foreign_host_returns_forbidden_before_handler_async()
 {
    let router = program(&Site::new(devui()));
    let foreign = Request::post("/agent/v1/responses/response-id/cancel");
    let reply = send(&router, empty(foreign.header("host", "attacker.example"))).await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn path_base_standard_conversations_route_with_loopback_host_reaches_handler_async() {
    let router = program(&Site::new(devui()));
    let reply = send(&router, empty(read("/agent/v1/conversations"))).await;
    assert_eq!(reply.json()["data"], json!([]));
}

fn hostile(path: &str) -> Request {
    let asked = Request::post(path).header("host", "attacker.example");
    let asked = asked.header("origin", "https://attacker.example");
    from(FAR, empty(asked.header("sec-fetch-site", "cross-site")))
}

#[tokio::test]
async fn path_base_similar_responses_route_with_foreign_host_reaches_handler_async() {
    let router = program(&Site::new(devui()));
    let reply = send(&router, hostile("/agent/v1/responses-other")).await;
    assert_eq!((reply.status, reply.text.as_str()), (200, "own"));
}

/// The rules of the screen are not the rules of the program.
#[tokio::test]
async fn unrelated_application_route_is_not_protected_async() {
    let router = program(&Site::new(devui()));
    let reply = send(&router, hostile("/application")).await;
    assert_eq!((reply.status, reply.text.as_str()), (200, "own"));
}

#[tokio::test]
async fn host_endpoint_outside_dev_ui_does_not_get_anti_framing_headers_async() {
    let router = program(&Site::new(devui()));
    let reply = send(&router, empty(read("/other"))).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-security-policy"), None);
    assert_eq!(reply.header("x-frame-options"), None);
}

async fn own_policy(request: Request, next: Next) -> axum::response::Response {
    let mut response = next.run(request).await;
    let name = HeaderName::from_static("content-security-policy");
    let policy = HeaderValue::from_static("default-src 'self'");
    response.headers_mut().append(name, policy);
    response
}

#[tokio::test]
async fn dev_ui_route_keeps_host_content_security_policy_async() {
    let router = Site::new(devui()).router().layer(from_fn(own_policy));
    let reply = send(&router, empty(read("/meta"))).await;
    assert_eq!(reply.status, 200);
    let mut policies = reply.headers("content-security-policy");
    policies.sort_unstable();
    assert_eq!(policies, ["default-src 'self'", "frame-ancestors 'none'"]);
    assert_eq!(reply.header("x-frame-options"), Some("DENY"));
}
