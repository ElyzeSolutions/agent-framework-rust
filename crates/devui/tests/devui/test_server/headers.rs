//! The headers of the answers, and the headers that a request must have.

use agent_framework_devui::access::hostname;
use agent_framework_devui::{DevUi, OpenAiProxy};
use agent_framework_testkit::{FakeTransport, HttpReply};
use axum::body::Body;
use axum::routing::get;
use http::{Request, StatusCode};
use serde_json::{Value, json};

use crate::helpers::mock_agent;
use crate::site::{Reply, Site, request, send};

const TOKEN: &str = "s3cret";

fn locked() -> Site {
    let devui = DevUi::new().entity(mock_agent("mock", "Mock", "hi"));
    Site::strict(devui.token(TOKEN))
}

fn order() -> http::request::Builder {
    let request = request("POST", "/v1/responses").header("content-type", "application/json");
    request.header("authorization", format!("Bearer {TOKEN}"))
}

fn stream_body() -> Body {
    let order = json!({ "metadata": { "entity_id": "mock" }, "input": "hello", "stream": true });
    order.to_string().into()
}

#[tokio::test]
async fn test_streaming_response_does_not_hardcode_acao_header() {
    let reply = locked().send(order().body(stream_body()).unwrap()).await;
    assert_ne!(reply.events(), Vec::<Value>::new());
    assert_eq!(reply.header("access-control-allow-origin"), None);
}

#[tokio::test]
async fn test_streaming_response_omits_connection_specific_header() {
    let reply = locked().send(order().body(stream_body()).unwrap()).await;
    let events = reply.events();
    assert_eq!(reply.header("connection"), None);
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    let id = events[0]["response"]["id"].as_str();
    assert_eq!(reply.header("x-response-id"), id);
}

#[tokio::test]
async fn test_streaming_response_openai_proxy_mode_omits_connection_specific_header() {
    let body = "data: {\"type\":\"response.created\"}\n\n";
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
    let devui = DevUi::new().openai(OpenAiProxy::new(service.clone()));
    let site = Site::strict(devui.token(TOKEN));
    let order = order().header("x-proxy-backend", "openai");
    let reply = site.send(order.body(stream_body()).unwrap()).await;
    assert_eq!(reply.events(), [json!({ "type": "response.created" })]);
    assert_eq!(reply.header("connection"), None);
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    assert_eq!(service.paths(), ["POST responses"]);
}

#[tokio::test]
async fn test_cors_default_does_not_allow_arbitrary_origin_even_on_localhost() {
    let site = locked();
    let question = request("OPTIONS", "/v1/entities")
        .header("origin", "https://evil.example")
        .header("access-control-request-method", "GET");
    let reply = site.send(question.body(Body::empty()).unwrap()).await;
    assert_eq!(reply.header("access-control-allow-origin"), None);
    let read = request("GET", "/v1/entities")
        .header("origin", "https://evil.example")
        .header("authorization", format!("Bearer {TOKEN}"));
    let reply = site.send(read.body(Body::empty()).unwrap()).await;
    assert_eq!(reply.header("access-control-allow-origin"), None);
}

fn has_no_frames(reply: &Reply) {
    let policy = reply.header("content-security-policy");
    assert_eq!(policy, Some("frame-ancestors 'none'"));
    assert_eq!(reply.header("x-frame-options"), Some("DENY"));
}

#[tokio::test]
async fn test_responses_forbid_framing_with_auth() {
    let site = locked();
    let paths = [
        ("/", 200),
        ("/assets/index.js", 200),
        ("/assets/does-not-exist.js", 404),
        ("/health", 200),
        ("/v1/entities", 401),
    ];
    for (path, status) in paths {
        let reply = site.get(path).await;
        assert_eq!(reply.status, status, "{path}");
        has_no_frames(&reply);
    }
    let read = request("GET", "/v1/entities").header("authorization", format!("Bearer {TOKEN}"));
    let reply = site.send(read.body(Body::empty()).unwrap()).await;
    assert_eq!(reply.status, 200);
    has_no_frames(&reply);
    let foreign = Request::get("/").header("host", "attacker.example");
    let reply = site.send(foreign.body(Body::empty()).unwrap()).await;
    assert_eq!(reply.status, 400);
    has_no_frames(&reply);
}

#[tokio::test]
async fn test_responses_forbid_framing_without_auth() {
    let site = Site::new(DevUi::new());
    for path in ["/", "/v1/entities"] {
        let reply = site.get(path).await;
        assert_eq!(reply.status, 200, "{path}");
        has_no_frames(&reply);
    }
}

/// The routes of a program that uses the routes of the screen keep their own policy. The screen adds its policy only to its own answers.
#[tokio::test]
async fn test_anti_framing_keeps_existing_content_security_policy() {
    let own = || async { [("content-security-policy", "default-src 'self'")] };
    let router = Site::new(DevUi::new())
        .router()
        .route("/custom-policy", get(own));
    let read = |path| request("GET", path).body(Body::empty()).unwrap();
    let reply = send(&router, read("/custom-policy")).await;
    assert_eq!(
        reply.headers("content-security-policy"),
        ["default-src 'self'"]
    );
    has_no_frames(&send(&router, read("/health")).await);
}

#[tokio::test]
async fn test_loopback_bind_rejects_non_allowlisted_host_header() {
    let site = Site::new(DevUi::new());
    for (host, status) in [
        ("evil.example", 400),
        ("127.0.0.1", 200),
        ("localhost:8080", 200),
    ] {
        assert_eq!(health(&site, host).await, status, "{host}");
    }
}

async fn health(site: &Site, host: &str) -> u16 {
    let request = Request::get("/health").header("host", host);
    site.send(request.body(Body::empty()).unwrap()).await.status
}

#[test]
fn test_hostname_from_host_header() {
    let cases = [
        ("127.0.0.1", "127.0.0.1"),
        ("127.0.0.1:8080", "127.0.0.1"),
        ("localhost:8080", "localhost"),
        ("LOCALHOST:8080", "localhost"),
        ("[::1]", "[::1]"),
        ("[::1]:8080", "[::1]"),
        ("[::FFFF:127.0.0.1]:8080", "[::ffff:127.0.0.1]"),
        ("::1", "::1"),
        ("", ""),
        ("[::1]evil.example", "[::1]evil.example"),
        ("[::1]:notaport", "[::1]:notaport"),
        ("[::1]]:8080", "[::1]]:8080"),
    ];
    for (header, name) in cases {
        assert_eq!(hostname(header), name);
    }
}

#[tokio::test]
async fn test_loopback_bind_accepts_ipv6_loopback_host_header() {
    for bind in ["127.0.0.1", "::1", "[::1]"] {
        let site = Site::strict(DevUi::new().host(bind).token(TOKEN));
        for host in ["[::1]", "[::1]:8080"] {
            assert_eq!(health(&site, host).await, 200, "{bind} {host}");
        }
        assert_eq!(health(&site, "evil.example:8080").await, 400);
    }
}

#[tokio::test]
async fn test_loopback_bind_rejects_malformed_bracketed_host() {
    let site = locked();
    for host in ["[::1]evil.example", "[::1]:notaport", "[::1]]:8080"] {
        assert_eq!(health(&site, host).await, 400, "{host}");
    }
}
