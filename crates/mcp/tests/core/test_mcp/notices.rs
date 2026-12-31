//! The server says that its lists changed.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_mcp::{McpError, McpServer, Notice};
use serde_json::json;
use tokio::sync::Semaphore;
use tokio::time::timeout;

use super::{settle, tools};
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::names;
use crate::support::record::Recorder;

/// How many times each list was loaded: tools, prompts.
fn loads(fake: &FakeServer) -> (usize, usize) {
    (fake.count("tools/list"), fake.count("prompts/list"))
}

async fn connect(fake: &FakeServer) -> McpServer {
    let server = fake.server();
    server.connect(&Values::new()).await.unwrap();
    server
}

/// A server that tells about changes of its lists over a stream.
fn modern() -> FakeServer {
    let fake = FakeServer::new().with_tools([tool("one")]);
    fake.change_facts(|facts| facts.list_changes = true);
    fake
}

fn unsupported() -> McpError {
    McpError::rpc(-32601, "Method not found")
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_message_handler_notification() {
    let fake = FakeServer::legacy();
    let _server = connect(&fake).await;
    assert_eq!(loads(&fake), (1, 1));
    fake.tell(Notice::ToolsChanged);
    settle().await;
    assert_eq!(loads(&fake), (2, 1));
    fake.tell(Notice::PromptsChanged);
    settle().await;
    assert_eq!(loads(&fake), (2, 2));
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_refreshes_catalogs_from_modern_subscription() {
    let fake = modern();
    let server = connect(&fake).await;
    assert_eq!(loads(&fake), (1, 1));
    fake.set_tools([tool("two")]);
    fake.set_prompts([prompt("three")]);
    fake.tell_watch(Notice::ToolsChanged);
    fake.tell_watch(Notice::PromptsChanged);
    settle().await;
    assert_eq!(loads(&fake), (2, 2));
    assert_eq!(names(&tools(&server).await), ["two", "three"]);
    server.close().await;
    settle().await;
    assert!(fake.log().contains(&"watch ended".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_reuses_and_closes_modern_catalog_subscription() {
    let fake = modern();
    let server = connect(&fake).await;
    server.connect(&Values::new()).await.unwrap();
    settle().await;
    assert_eq!(fake.log(), ["connect 1", "watch 1"]);
    server.close().await;
    settle().await;
    let log = fake.log();
    let count = |line: &str| log.iter().filter(|other| *other == line).count();
    assert_eq!((count("watch 1"), count("watch ended")), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_reopens_catalog_subscription_after_stream_termination() {
    let fake = modern();
    let server = connect(&fake).await;
    fake.set_tools([tool("two")]);
    fake.end_watch();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Nobody told about the change while the stream was gone, so the lists load again.
    assert_eq!(
        fake.log(),
        ["connect 1", "watch 1", "watch ended", "watch 1"]
    );
    assert_eq!(loads(&fake), (2, 2));
    assert_eq!(names(&tools(&server).await), ["two"]);
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_close_cancels_subscription_recovery_backoff() {
    let fake = modern();
    let server = connect(&fake).await;
    fake.end_watch();
    settle().await;
    server.close().await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    let watches = fake.log().iter().filter(|line| *line == "watch 1").count();
    assert_eq!(watches, 1);
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_replaces_modern_catalog_subscription_on_reset() {
    let fake = modern();
    let server = connect(&fake).await;
    server.close().await;
    server.connect(&Values::new()).await.unwrap();
    settle().await;
    let expected = [
        "connect 1",
        "watch 1",
        "watch ended",
        "close 1",
        "connect 2",
        "watch 2",
    ];
    let mut log = fake.log();
    // The stream ends in the background, so its place beside the end of the connection is free.
    log[2..4].sort_by_key(|line| line.starts_with("close"));
    assert_eq!(log, expected);
    server.close().await;
    settle().await;
    assert_eq!(
        fake.log()
            .iter()
            .filter(|line| *line == "watch ended")
            .count(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_uses_legacy_catalog_notifications_when_subscription_is_unsupported() {
    let fake = modern();
    fake.fail_watch(unsupported());
    let _server = connect(&fake).await;
    fake.tell(Notice::ToolsChanged);
    fake.tell(Notice::PromptsChanged);
    settle().await;
    assert_eq!(loads(&fake), (2, 2));
    // It does not ask again for a stream that the server does not have.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(fake.log(), ["connect 1", "watch failed"]);
}

#[tokio::test]
async fn test_caller_owned_client_warns_when_legacy_catalog_refresh_is_caller_managed() {
    let (recorder, _guard) = Recorder::start();
    let fake = FakeServer::legacy();
    fake.change_facts(|facts| facts.list_changes = true);
    let server = fake.over_given_link().build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    let warnings = recorder.warnings();
    let expected = "Automatic legacy catalog refresh is unavailable for a caller-owned Client";
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains(expected), "{warnings:?}");
    assert!(!fake.log().iter().any(|line| line.starts_with("watch")));
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_closes_subscription_before_reload_tasks_and_exit_stack() {
    let fake = modern();
    let server = connect(&fake).await;
    let gate = Arc::new(Semaphore::new(0));
    let wait = Arc::clone(&gate);
    let fake = fake.on_async("tools/list", move |_| {
        let wait = Arc::clone(&wait);
        async move {
            wait.acquire().await.unwrap().forget();
            Ok(json!({"tools": [tool("late")]}))
        }
    });
    fake.tell_watch(Notice::ToolsChanged);
    settle().await;
    assert_eq!(fake.count("tools/list"), 2);
    server.close().await;
    // The load of before must not write a list after the end.
    gate.add_permits(10);
    settle().await;
    let list = server.remote_tools(&Values::new()).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].remote_name(), "one");
    let log = fake.log();
    assert!(
        log.contains(&"watch ended".into()) && log.contains(&"close 1".into()),
        "{log:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_message_handler_does_not_block_receive_loop() {
    let fake = FakeServer::legacy();
    let _server = connect(&fake).await;
    let gate = Arc::new(Semaphore::new(0));
    let wait = Arc::clone(&gate);
    let fake = fake.on_async("tools/list", move |_| {
        let wait = Arc::clone(&wait);
        async move {
            wait.acquire().await.unwrap().forget();
            Ok(json!({"tools": []}))
        }
    });
    // It comes back although the list waits.
    fake.tell(Notice::ToolsChanged);
    settle().await;
    assert_eq!((fake.count("tools/list"), gate.available_permits()), (2, 0));
    gate.add_permits(1);
    settle().await;
    assert_eq!(gate.available_permits(), 0);
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_message_handler_reload_failure_is_logged() {
    const SECRET: &str = "founder-secret-token";
    for allow in [true, false] {
        let (recorder, _guard) = Recorder::start();
        let fake = FakeServer::legacy();
        let server = fake.builder().traces_sensitive_data(allow).build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        fake.next(
            "tools/list",
            Err(McpError::Other(format!("failed: {SECRET}"))),
        );
        fake.tell(Notice::ToolsChanged);
        settle().await;
        assert_eq!(fake.count("tools/list"), 2);
        let warnings = recorder.warnings();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("did not load again"), "{warnings:?}");
        assert_eq!(recorder.everything().contains(SECRET), allow);
    }
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_message_handler_cancel_and_replace() {
    let fake = FakeServer::legacy();
    let server = connect(&fake).await;
    let gate = Arc::new(Semaphore::new(0));
    let wait = Arc::clone(&gate);
    let fake = fake.on_async("tools/list", move |_| {
        let wait = Arc::clone(&wait);
        async move {
            wait.acquire().await.unwrap().forget();
            Ok(json!({"tools": [tool("new")]}))
        }
    });
    for expected in [2, 3] {
        fake.tell(Notice::ToolsChanged);
        settle().await;
        assert_eq!(fake.count("tools/list"), expected);
    }
    // One answer is enough: the first load does not wait any more.
    gate.add_permits(1);
    settle().await;
    let list = timeout(Duration::from_secs(1), tools(&server))
        .await
        .unwrap();
    assert_eq!(names(&list), ["new"]);
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_cleans_up_when_catalog_subscription_setup_fails() {
    // Python gives the connection up. Here it is good for calls, and the stream opens later.
    let fake = modern();
    fake.fail_watch(McpError::Other("subscription failed".into()));
    let server = connect(&fake).await;
    assert_eq!(names(&tools(&server).await), ["one"]);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fake.log(), ["connect 1", "watch failed", "watch 1"]);
    server.close().await;
    settle().await;
    // The stream ends before the link that carries it.
    assert_eq!(fake.log()[3..], ["watch ended", "close 1"]);
}
