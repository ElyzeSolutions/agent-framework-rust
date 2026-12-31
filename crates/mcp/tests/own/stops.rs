//! Work that nobody waits for any more.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::{McpError, McpServer};
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::settle;
use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::gate::Gate;
use crate::support::names;

/// A server that is slow with its first answer to a method.
fn slow(method: &'static str, first: &Gate) -> FakeServer {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let first = first.clone();
    fake.on_async(method, move |_| {
        let is_first = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
        let first = first.clone();
        async move {
            if is_first {
                first.pass().await;
            }
            Ok(match method {
                "tools/list" => json!({"tools": [tool("a")]}),
                _ => text_result("ok"),
            })
        }
    })
}

#[tokio::test]
async fn a_dropped_call_leaves_the_connection_for_the_others() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let server = fake.server();
    let call = {
        let server = server.clone();
        tokio::spawn(async move { server.call_tool("a", JsonMap::new(), &Values::new()).await })
    };
    gate.arrival().await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    let values = Values::new();
    let next = server.call_tool("a", JsonMap::new(), &values);
    in_time(next).await.unwrap();
    // The dropped call does not hold up the end.
    in_time(server.close()).await;
    assert_eq!(fake.connects(), 1);
}

#[tokio::test]
async fn a_dropped_start_does_not_block_the_next_run() {
    for method in ["connect", "tools/list"] {
        let gate = Gate::new();
        let fake = slow("tools/list", &gate);
        if method == "connect" {
            fake.stop_connects(&gate);
        }
        let server = fake.server();
        let start = {
            let server = server.clone();
            tokio::spawn(async move { server.connect(&Values::new()).await })
        };
        gate.arrival().await;
        start.abort();
        assert!(start.await.unwrap_err().is_cancelled());
        if method == "connect" {
            fake.stop_connects(&{
                let open = Gate::new();
                open.open();
                open
            });
            gate.open();
        }
        let values = Values::new();
        let tools = in_time(server.tools(&values, None)).await.unwrap();
        assert_eq!(names(&tools), ["a"], "{method}");
    }
}

#[tokio::test]
async fn one_of_two_waiting_runs_can_stop() {
    let gate = Gate::new();
    let fake = slow("tools/list", &gate);
    let server = fake.server();
    let run = |server: &McpServer| {
        let server = server.clone();
        tokio::spawn(async move { server.tools(&Values::new(), None).await })
    };
    let first = run(&server);
    gate.arrival().await;
    let second = run(&server);
    settle().await;
    first.abort();
    let tools = in_time(second).await.unwrap().unwrap();
    assert_eq!(names(&tools), ["a"]);
    assert_eq!(fake.connects(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_call_that_takes_too_long_is_a_typed_error() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let limit = Duration::from_secs(3);
    let server = fake.builder().request_timeout(limit).build().unwrap();
    let values = Values::new();
    let error = server.call_tool("a", JsonMap::new(), &values).await;
    let error = error.unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&McpError::TimedOut(limit)));
    server
        .call_tool("a", JsonMap::new(), &values)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_tool_works_after_the_program_dropped_its_server() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let tools = fake.server().tools(&Values::new(), None).await.unwrap();
    let result = crate::support::run(&tools[0], json!({})).await.unwrap();
    assert_eq!(crate::support::text(&result), "ok");
    assert_eq!(fake.connects(), 1);
}
