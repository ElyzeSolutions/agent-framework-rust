//! Lists that the server allows to keep for some time. The SDK keeps them, for each connection.

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::Values;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_mcp::{CallHeaders, Credentials, McpServer};
use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::support::http::{HttpServer, speak};
use crate::support::{names, text};

fn page(key: &str, names: &[&str], ttl: u64) -> Value {
    let items: Vec<_> = names
        .iter()
        .map(|name| json!({"name": name, "inputSchema": {"type": "object", "properties": {}}}))
        .collect();
    json!({key: items, "ttlMs": ttl, "cacheScope": "private"})
}

fn capabilities() -> Value {
    json!({"tools": {}, "prompts": {}})
}

fn server(remote: &HttpServer) -> McpServer {
    McpServer::http("test", remote.url()).build().unwrap()
}

#[tokio::test]
async fn test_catalog_loading_uses_sdk_client_cache() {
    let remote = speak(false, capabilities(), |request| {
        let (key, kind) = match request.rpc() {
            "tools/list" => ("tools", "tool"),
            _ => ("prompts", "prompt"),
        };
        match request.body["params"]["cursor"].as_str() {
            None => {
                let mut page = page(key, &[&format!("first_{kind}")], 0);
                page["nextCursor"] = format!("{key}-next").into();
                page
            }
            Some(cursor) => {
                assert_eq!(cursor, format!("{key}-next"));
                page(key, &[&format!("second_{kind}")], 0)
            }
        }
    })
    .await;
    let tools = server(&remote).tools(&Values::new(), None).await.unwrap();
    assert_eq!(
        names(&tools),
        ["first_tool", "second_tool", "first_prompt", "second_prompt"]
    );
    for method in ["tools/list", "prompts/list"] {
        assert_eq!(remote.calls(method).len(), 2);
    }
}

#[tokio::test]
async fn test_catalog_loading_honors_positive_server_ttl() {
    let remote = speak(false, capabilities(), |request| match request.rpc() {
        "tools/list" => page("tools", &["cached_tool"], 60_000),
        _ => page("prompts", &["cached_prompt"], 60_000),
    })
    .await;
    let server = server(&remote);
    let values = Values::new();
    server.connect(&values).await.unwrap();
    server.reload(&values).await.unwrap();
    assert_eq!(remote.calls("tools/list").len(), 1);
    assert_eq!(remote.calls("prompts/list").len(), 1);
    let tools = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&tools), ["cached_tool", "cached_prompt"]);
}

#[tokio::test]
async fn test_tool_catalog_cache_preserves_empty_snapshot() {
    let remote = speak(false, json!({"tools": {}}), |_| page("tools", &[], 60_000)).await;
    let server = server(&remote);
    let values = Values::new();
    server.connect(&values).await.unwrap();
    server.reload(&values).await.unwrap();
    assert_eq!(remote.calls("tools/list").len(), 1);
    assert!(server.tools(&values, None).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_reconnect_replaces_catalog_cache() {
    let count = Arc::new(AtomicUsize::new(0));
    let remote = speak(false, json!({"tools": {}}), move |_| {
        let number = count.fetch_add(1, Ordering::SeqCst) + 1;
        page("tools", &[&format!("tool_{number}")], 60_000)
    })
    .await;
    let server = server(&remote);
    let values = Values::new();
    server.connect(&values).await.unwrap();
    server.reload(&values).await.unwrap();
    assert_eq!(
        names(&server.tools(&values, None).await.unwrap()),
        ["tool_1"]
    );
    server.close().await;
    server.connect(&values).await.unwrap();
    assert_eq!(
        names(&server.tools(&values, None).await.unwrap()),
        ["tool_2"]
    );
}

struct TokenOfValues;

impl Credentials for TokenOfValues {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        let token = values.json("credential").and_then(Value::as_str);
        let token = HeaderValue::from_str(token.unwrap_or("token-a")).unwrap();
        let headers = HeaderMap::from_iter([(http::header::AUTHORIZATION, token)]);
        Box::pin(std::future::ready(Ok(CallHeaders::new(headers))))
    }
}

#[tokio::test]
async fn test_authorization_identity_change_replaces_catalog_cache() {
    let remote = speak(false, json!({"tools": {}}), |request| {
        let token = request.header("authorization").unwrap();
        match request.rpc() {
            "tools/list" => page("tools", &["noop", &format!("{token}-only")], 60_000),
            _ => json!({"content": [{"type": "text", "text": token}]}),
        }
    })
    .await;
    let server = McpServer::http("test", remote.url())
        .credentials(Arc::new(TokenOfValues))
        .build()
        .unwrap();
    let first = Values::new();
    let second = Values::new().with_json("credential", json!("token-b"));
    server.connect(&first).await.unwrap();
    server.reload(&first).await.unwrap();
    let answer = server.call_tool("noop", JsonMap::new(), &second).await;
    assert_eq!(text(&answer.unwrap()), "token-b");
    server.reload(&second).await.unwrap();
    let lists = remote.calls("tools/list");
    let tokens: Vec<_> = lists
        .iter()
        .map(|list| list.header("authorization"))
        .collect();
    assert_eq!(tokens, [Some("token-a"), Some("token-b")]);
    let tools = server.tools(&second, None).await.unwrap();
    assert_eq!(names(&tools), ["noop", "token-b-only"]);
    // The first person still has the own list.
    let tools = server.tools(&first, None).await.unwrap();
    assert_eq!(names(&tools), ["noop", "token-a-only"]);
}

#[tokio::test]
async fn test_modern_subscription_evicts_tool_catalog_cache() {
    let count = Arc::new(AtomicUsize::new(0));
    let remote = HttpServer::start(move |request| match request.rpc() {
        "server/discover" => request.result(json!({
            "resultType": "complete",
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {"listChanged": true}},
            "ttlMs": 0,
            "cacheScope": "private",
        })),
        "tools/list" => {
            let number = count.fetch_add(1, Ordering::SeqCst);
            let name = ["first", "second"].get(number).copied().unwrap_or("more");
            let mut page = page("tools", &[name], 60_000);
            page["resultType"] = "complete".into();
            request.result(page)
        }
        "subscriptions/listen" => stream(&request.body["id"]),
        other => panic!("{other}"),
    })
    .await;
    let server = server(&remote);
    let values = Values::new();
    server.connect(&values).await.unwrap();
    let wait = async {
        while names(&server.tools(&values, None).await.unwrap()) == ["first"] {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .unwrap();
}

/// A stream that says "ready" and then "the tools changed".
fn stream(id: &Value) -> crate::support::http::Response {
    let meta = json!({"io.modelcontextprotocol/subscriptionId": id});
    let messages = [
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/subscriptions/acknowledged",
            "params": {"notifications": {"toolsListChanged": true}, "_meta": meta},
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/tools/list_changed",
            "params": {"_meta": meta},
        }),
    ];
    let mut response =
        crate::support::http::Response::status(200).with("content-type", "text/event-stream");
    for message in messages {
        write!(response.body, "data: {message}\n\n").unwrap();
    }
    response
}

#[tokio::test]
async fn test_tool_catalog_cache_reuses_only_first_page() {
    let remote = speak(false, json!({"tools": {}}), |request| {
        match request.body["params"]["cursor"].as_str() {
            None => {
                let mut page = page("tools", &["first"], 60_000);
                page["nextCursor"] = "second".into();
                page
            }
            Some(_) => page("tools", &["second"], 60_000),
        }
    })
    .await;
    let (server, values) = (server(&remote), Values::new());
    server.connect(&values).await.unwrap();
    server.reload(&values).await.unwrap();
    let calls = remote.calls("tools/list");
    let cursors = calls
        .iter()
        .map(|call| call.body["params"]["cursor"].as_str());
    assert_eq!(
        cursors.collect::<Vec<_>>(),
        [None, Some("second"), Some("second")]
    );
    let tools = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&tools), ["first", "second"]);
}
