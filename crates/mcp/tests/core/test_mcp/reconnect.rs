//! A connection that ends while the lists load.

use agent_framework_core::Values;
use agent_framework_mcp::McpError;
use serde_json::{Value, json};

use super::{failure, reload, remote, tools};
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::names;

fn unknown_method() -> McpError {
    McpError::rpc(-32601, "Method 'ping' is not available.")
}

#[tokio::test]
async fn test_ensure_connected_skips_future_pings_when_ping_is_not_available() {
    let fake = FakeServer::legacy().on("ping", |_| Err(unknown_method()));
    let server = fake.server();
    tools(&server).await;
    for _ in 0..3 {
        reload(&server).await.unwrap();
    }
    assert_eq!((fake.count("ping"), fake.connects()), (1, 1));
}

#[tokio::test]
async fn test_ensure_connected_reconnects_on_failed_ping() {
    let fake = FakeServer::legacy();
    let server = fake.server();
    tools(&server).await;
    fake.next("ping", Err(McpError::Other("closed".into())));
    reload(&server).await.unwrap();
    assert_eq!((fake.count("ping"), fake.connects()), (1, 2));
}

#[tokio::test]
async fn test_ensure_connected_wraps_reconnect_failure() {
    let fake = FakeServer::legacy();
    let server = fake.server();
    tools(&server).await;
    fake.next("ping", Err(McpError::Other("closed".into())));
    fake.fail_connect(McpError::Other("still closed".into()));
    let text = failure(reload(&server).await);
    assert!(
        text.starts_with("Failed to reconnect to MCP server"),
        "{text}"
    );
    assert!(text.contains("still closed"), "{text}");
}

async fn assert_reconnects(method: &'static str) {
    let fake = FakeServer::new();
    fake.next(method, Err(McpError::Closed));
    assert!(tools(&fake.server()).await.is_empty());
    let links: Vec<_> = fake.seen(method).iter().map(|seen| seen.link).collect();
    assert_eq!(links, [1, 2]);
}

#[tokio::test]
async fn test_load_tools_reconnects_on_closed_resource_when_ping_is_unavailable() {
    assert_reconnects("tools/list").await;
}

#[tokio::test]
async fn test_load_prompts_reconnects_on_closed_resource_when_ping_is_unavailable() {
    assert_reconnects("prompts/list").await;
}

/// The first connection ends at the second page. The new one has another list.
async fn assert_starts_again(method: &'static str, entry: fn(&str) -> Value) {
    let key = method.trim_end_matches("/list");
    let fake = FakeServer::new().on(method, move |_| Ok(json!({ key: [entry("second")] })));
    fake.next(
        method,
        Ok(json!({ key: [entry("first")], "nextCursor": "second" })),
    );
    fake.next(method, Err(McpError::Lost));
    assert_eq!(names(&tools(&fake.server()).await), ["second"]);
    let seen = fake.seen(method);
    let seen: Vec<_> = seen
        .iter()
        .map(|seen| (seen.link, seen.params.get("cursor")))
        .collect();
    assert_eq!(seen, [(1, None), (1, Some(&json!("second"))), (2, None)]);
}

#[tokio::test]
async fn test_load_tools_restarts_snapshot_after_closed_resource_on_continuation_page() {
    assert_starts_again("tools/list", tool).await;
}

#[tokio::test]
async fn test_load_prompts_restarts_snapshot_after_closed_resource_on_continuation_page() {
    assert_starts_again("prompts/list", prompt).await;
}

async fn assert_gives_up(method: &'static str, noun: &str) {
    let fake = FakeServer::new().on(method, |_| Err(McpError::Closed));
    let server = fake.server();
    let text = failure(server.connect(&Values::new()).await);
    assert_eq!(text, format!("Failed to load {noun} - connection lost."));
    assert_eq!((fake.connects(), fake.count(method)), (2, 2));
    assert!(remote(&server).await.is_empty());
}

#[tokio::test]
async fn test_load_tools_fails_after_closed_resource_retry_is_exhausted() {
    assert_gives_up("tools/list", "tools").await;
}

#[tokio::test]
async fn test_load_prompts_fails_after_closed_resource_retry_is_exhausted() {
    assert_gives_up("prompts/list", "prompts").await;
}

#[tokio::test]
async fn test_framework_owned_discovery_reconnects_before_connect_and_after_close() {
    let fake = FakeServer::new();
    let server = fake.server();
    tools(&server).await;
    server.close().await;
    tools(&server).await;
    assert_eq!(fake.connects(), 2);
    assert_eq!(
        (fake.count("tools/list"), fake.count("prompts/list")),
        (2, 2)
    );
}
