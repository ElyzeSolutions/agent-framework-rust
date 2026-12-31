//! One screen in front of several agent servers. A foreign `Host` gets the status 400 as in Python, and not 403 as in .NET.

use agent_framework_devui::{Backend, DevUi, Gather};
use agent_framework_testkit::{ActingAgent, FakeTransport, HttpReply};
use axum::body::Body;
use http::Request;
use serde_json::{Value, json};

use crate::front::{Front, Near, agreeing};
use crate::site::{Reply, Site, request};

/// Sends one request and gives the one that the agent server got, for example `GET v1/conversations`.
async fn passed(path: &str) -> String {
    let service = agreeing();
    let reply = Front::with(service.clone()).get(path).await;
    assert_eq!(reply.status, 200, "{path}: {}", reply.text);
    let mut paths = service.paths();
    assert_eq!(paths.len(), 1);
    paths.remove(0)
}

/// The question for the server `writer-agent`, after the change of the id.
async fn question(asked: &str) -> String {
    let service = agreeing();
    let backends = ["writer-agent", "editor-agent"]
        .map(|name| Backend::with_transport(name, service.clone()).unwrap());
    let front = Front::new(backends.into_iter().fold(Gather::new(), Gather::backend));
    front.get(&format!("/v1/conversations{asked}")).await.json();
    let path = service.sent().remove(0).path;
    path.strip_prefix("v1/conversations").unwrap().to_owned()
}

#[tokio::test]
async fn rewrite_agent_id_in_query_string_with_prefixed_agent_id_rewrites_to_unprefixed() {
    let question = question("?agent_id=writer-agent%2Fwriter").await;
    assert_eq!(question, "?agent_id=writer");
}

#[tokio::test]
async fn rewrite_agent_id_in_query_string_with_other_params_preserves_other_params() {
    let question = question("?agent_id=writer-agent%2Fwriter&conversation_id=123&page=5").await;
    assert_eq!(question, "?agent_id=writer&conversation_id=123&page=5");
}

#[tokio::test]
async fn rewrite_agent_id_in_query_string_agent_id_not_first_still_rewrites() {
    let question = question("?page=1&agent_id=editor-agent%2Feditor&limit=10").await;
    assert_eq!(question, "?page=1&agent_id=editor&limit=10");
}

#[tokio::test]
async fn rewrite_agent_id_in_query_string_special_chars_in_agent_id_url_encodes_correctly() {
    let question = question("?agent_id=writer-agent%2Fmy-agent%26page%3D2").await;
    assert_eq!(question, "?agent_id=my-agent%26page%3D2");
}

/// Without the name of a server there is nothing to change.
#[tokio::test]
async fn rewrite_agent_id_in_query_string_empty_query_string_returns_empty_string() {
    assert_eq!(question("").await, "");
    assert_eq!(question("?agent_id=simple").await, "?agent_id=simple");
}

#[tokio::test]
async fn dev_ui_resource_no_annotations_resolve_backends_returns_empty() {
    let front = Front::new(Gather::new());
    assert_eq!(
        front.get("/v1/entities").await.json(),
        json!({ "entities": [] })
    );
    assert_eq!(front.get("/v1/conversations").await.status, 502);
}

#[tokio::test]
async fn resolve_backends_late_endpoint_allocation_discovers_backend() {
    let front = Front::new(Gather::new());
    let list = json!({ "entities": [{ "id": "writer" }] });
    let service = FakeTransport::new().otherwise(HttpReply::json(&list));
    let backend = Backend::with_transport("writing", service).unwrap();
    front.server.add(backend);
    let listed = front.get("/v1/entities").await.json();
    assert_eq!(listed["entities"][0]["id"], "writing/writer");
}

#[tokio::test]
async fn prefixed_entity_id_format_extracts_correctly() {
    for (id, name, rest) in [
        ("writer-agent/writer", "writer-agent", "writer"),
        ("editor-agent/editor", "editor-agent", "editor"),
        ("custom/my-agent", "custom", "my-agent"),
        ("prefix/sub/path", "prefix", "sub/path"),
    ] {
        let service = agreeing();
        let backend = Backend::with_transport(name, service.clone()).unwrap();
        let front = Front::new(Gather::new().backend(backend));
        let order = json!({ "metadata": { "entity_id": id }, "input": "go" });
        front.post("/v1/responses", &order).await.json();
        assert_eq!(service.bodies()[0]["metadata"]["entity_id"], rest);
    }
}

#[tokio::test]
async fn validate_proxy_target_target_stays_on_configured_backend_returns_target_uri() {
    assert!(Backend::new("one", "http://localhost:5000").is_ok());
    let path = "v1/conversations";
    assert_eq!(passed("/v1/conversations").await, format!("GET {path}"));
}

/// The path for a server always begins with `v1/`, so no path of a caller names another server.
#[tokio::test]
async fn validate_proxy_target_target_leaves_configured_backend_returns_null() {
    for address in ["this is not a url", "ftp://localhost:5000", "//localhost"] {
        assert!(Backend::new("one", address).is_err(), "{address}");
    }
    for path in [
        "http://alternate.example/data",
        "/alternate.example/data",
        "https://localhost:5000/data",
    ] {
        let passed = passed(&format!("/v1/conversations/{path}")).await;
        assert_eq!(passed, format!("GET v1/conversations/{path}"));
    }
    for path in ["../../meta", "%2e%2e/%2E%2E/meta", "conv_1/../../../meta"] {
        let service = agreeing();
        let front = Front::with(service.clone());
        for route in ["/v1/conversations", "/v1/entities/test-backend"] {
            let reply = front.get(&format!("{route}/{path}")).await;
            assert_eq!(reply.status, 400, "{route}/{path}");
        }
        assert!(service.sent().is_empty());
    }
}

/// The server gets the letters as the caller wrote them, so it reads the same name.
#[tokio::test]
async fn proxy_request_entity_route_preserves_backslashes_in_identifier_async() {
    let passed = passed("/v1/entities/test-backend/item%5C..%5Cdetails").await;
    assert_eq!(passed, "GET v1/entities/item%5C..%5Cdetails");
}

#[tokio::test]
async fn proxy_request_catch_all_route_preserves_backslashes_in_path_async() {
    let passed = passed("/v1/conversations/item%5C..%5Cdetails?limit=10").await;
    assert_eq!(passed, "GET v1/conversations/item%5C..%5Cdetails?limit=10");
}

#[tokio::test]
async fn proxy_request_entity_route_preserves_nested_path_async() {
    let passed = passed("/v1/entities/test-backend/agent/details").await;
    assert_eq!(passed, "GET v1/entities/agent/details");
}

#[tokio::test]
async fn proxy_request_route_value_preserves_reserved_characters_async() {
    for (route, target) in [
        ("/v1/conversations", "v1/conversations"),
        ("/v1/entities/test-backend", "v1/entities"),
    ] {
        let passed = passed(&format!("{route}/item%3Fpart%23name%25")).await;
        assert_eq!(passed, format!("GET {target}/item%3Fpart%23name%25"));
    }
}

#[tokio::test]
async fn proxy_request_catch_all_route_preserves_nested_path_async() {
    let passed = passed("/v1/conversations/conv_123/items?value=one%26two").await;
    assert_eq!(
        passed,
        "GET v1/conversations/conv_123/items?value=one%26two"
    );
}

#[tokio::test]
async fn hosted_service_without_dashboard_reports_healthy_with_tracing_disabled_async() {
    let front = Front::new(Gather::new());
    assert_eq!(front.get("/health").await.status, 200);
    let meta = front.get("/meta").await.json();
    for name in ["instrumentation", "tracing", "trace_retrieval"] {
        assert_eq!(meta["capabilities"][name], false, "{name}");
    }
}

#[tokio::test]
async fn entity_discovery_compound_backend_prefix_routes_discovered_entity_async() {
    let list = json!({ "entities": [{ "name": "draft" }] });
    let service = agreeing().reply(HttpReply::json(&list));
    let backend = Backend::with_transport("team/writers", service.clone()).unwrap();
    let front = Front::new(Gather::new().backend(backend));
    let listed = front.get("/v1/entities").await.json();
    let entity = &listed["entities"][0];
    assert_eq!(entity["id"], "team/writers/draft");
    assert_eq!(entity["_backend"], "team/writers");
    assert_eq!(entity["_original_id"], "draft");
    let detail = front.get("/v1/entities/team/writers/draft").await;
    assert_eq!(detail.status, 200);
    assert_eq!(
        service.paths(),
        ["GET v1/entities", "GET v1/entities/draft"]
    );
}

#[tokio::test]
async fn proxy_request_conversation_route_forwards_to_configured_backend_async() {
    let passed = passed("/v1/conversations?limit=10").await;
    assert_eq!(passed, "GET v1/conversations?limit=10");
}

#[tokio::test]
async fn dev_ui_route_serves_embedded_frontend_without_contacting_backend_async() {
    let service = agreeing();
    let front = Front::with(service.clone());
    for path in ["/devui/", "/devui/index.html?v=1", "/devui/assets/index.js"] {
        let reply = front.get(path).await;
        assert_eq!(reply.status, 200, "{path}");
        assert_ne!(reply.text, "");
    }
    assert!(service.sent().is_empty());
}

/// A client removes the `..` itself. A request that still has it is refused.
#[tokio::test]
async fn proxy_request_normalized_path_forwards_to_configured_backend_async() {
    assert_eq!(passed("/v1/conversations").await, "GET v1/conversations");
    let service = agreeing();
    let front = Front::with(service.clone());
    let reply = front.get("/v1/conversations/../conversations").await;
    assert_eq!(reply.status, 400);
    assert!(service.sent().is_empty());
}

fn post(headers: &[(&str, &str)]) -> Request<Body> {
    let mut asked = Request::post("/v1/conversations");
    if !headers.iter().any(|(name, _)| *name == "host") {
        asked = asked.header("host", "127.0.0.1:8080");
    }
    for (name, value) in headers {
        asked = asked.header(*name, *value);
    }
    asked.body(Body::empty()).unwrap()
}

/// The status, and how many requests the agent server got.
async fn posted(headers: &[(&str, &str)]) -> (u16, usize) {
    let service = agreeing();
    let reply = Front::with(service.clone()).send(post(headers)).await;
    (reply.status, service.sent().len())
}

const SAME: (&str, &str) = ("origin", "http://127.0.0.1:8080");

#[tokio::test]
async fn proxy_request_foreign_host_is_rejected_before_backend_async() {
    assert_eq!(posted(&[("host", "attacker.example")]).await, (400, 0));
}

#[tokio::test]
async fn proxy_request_mismatched_origin_post_is_rejected_before_backend_async() {
    let posted = posted(&[("origin", "https://attacker.example")]).await;
    assert_eq!(posted, (403, 0));
}

#[tokio::test]
async fn proxy_request_cross_site_fetch_post_is_rejected_before_backend_async() {
    let posted = posted(&[("sec-fetch-site", "cross-site")]).await;
    assert_eq!(posted, (403, 0));
}

#[tokio::test]
async fn proxy_request_same_origin_post_is_forwarded_async() {
    let posted = posted(&[SAME, ("sec-fetch-site", "same-origin")]).await;
    assert_eq!(posted, (200, 1));
}

#[tokio::test]
async fn proxy_request_non_browser_post_is_forwarded_async() {
    assert_eq!(posted(&[]).await, (200, 1));
}

/// A server of this package, which would refuse a page that it does not know.
fn real_server() -> Near {
    Near(Site::new(DevUi::new().agent(ActingAgent::saying("yes"))).router())
}

#[tokio::test]
async fn proxy_request_same_origin_post_to_dev_ui_backend_preserves_application_headers_only_async()
{
    let headers = [
        SAME,
        ("sec-fetch-site", "same-origin"),
        ("sec-fetch-mode", "cors"),
        ("authorization", "Bearer backend-token"),
        ("cookie", "session=1"),
        ("x-own", "1"),
    ];
    let reply = Front::with(real_server()).send(post(&headers)).await;
    assert_eq!(reply.json()["object"], "conversation");
    let service = agreeing();
    Front::with(service.clone()).send(post(&headers)).await;
    let sent = service.sent().remove(0).headers;
    assert_eq!(sent["authorization"], "Bearer backend-token");
    assert_eq!(sent["x-own"], "1");
    for name in [
        "origin",
        "sec-fetch-site",
        "sec-fetch-mode",
        "cookie",
        "host",
    ] {
        assert!(!sent.contains_key(name), "{name}");
    }
}

fn has_no_frames(reply: &Reply) {
    let policy = reply.header("content-security-policy");
    assert_eq!(policy, Some("frame-ancestors 'none'"));
    assert_eq!(reply.header("x-frame-options"), Some("DENY"));
}

#[tokio::test]
async fn response_forbids_framing_async() {
    let front = Front::with(agreeing());
    for path in ["/devui/index.html", "/v1/conversations", "/health"] {
        let reply = front.get(path).await;
        assert_eq!(reply.status, 200, "{path}");
        has_no_frames(&reply);
    }
}

#[tokio::test]
async fn rejected_response_forbids_framing_async() {
    let foreign = Request::get("/devui/index.html").header("host", "attacker.example");
    let foreign = foreign.body(Body::empty()).unwrap();
    let reply = Front::with(agreeing()).send(foreign).await;
    assert_eq!(reply.status, 400);
    has_no_frames(&reply);
}

#[tokio::test]
async fn proxied_response_from_dev_ui_backend_does_not_duplicate_anti_framing_policy_async() {
    let front = Front::with(real_server());
    let asked = request("GET", "/v1/conversations").body(Body::empty());
    let reply = front.send(asked.unwrap()).await;
    assert_eq!(reply.json()["data"], Value::Array(Vec::new()));
    has_no_frames(&reply);
}
