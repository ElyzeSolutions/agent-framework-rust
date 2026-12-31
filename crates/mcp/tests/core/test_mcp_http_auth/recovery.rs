//! A connection that ends during a call, for a server with persons.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_mcp::{McpError, McpServer, McpServerBuilder};
use http::HeaderMap;
use serde_json::json;
use tokio::task::JoinHandle;

use super::support::{header, in_time};
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::gate::Gate;
use crate::support::{names, text};

fn builder(fake: &FakeServer) -> McpServerBuilder {
    let headers = HeaderMap::from_iter([header("authorization", "token-a")]);
    fake.builder().headers(headers)
}

fn fake() -> FakeServer {
    FakeServer::new().with_tools([tool("record")])
}

fn call(server: &McpServer) -> JoinHandle<Result<String>> {
    let server = server.clone();
    tokio::spawn(async move {
        let values = Values::new();
        let result = server.call_tool("record", JsonMap::new(), &values).await;
        Ok(text(&result?))
    })
}

#[tokio::test]
async fn test_close_interrupts_recovery_without_retry_and_explicit_reconnect_still_works() {
    in_time(async {
        let fake = fake();
        let server = builder(&fake).build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        fake.next("tools/call", Err(McpError::Closed));
        let gate = Gate::new();
        fake.stop_connects(&gate);
        let calling = call(&server);
        gate.arrival().await;
        let closing = {
            let server = server.clone();
            tokio::spawn(async move { server.close().await })
        };
        tokio::task::yield_now().await;
        gate.open();
        let error = calling.await.unwrap().unwrap_err();
        assert!(error.message().contains("interrupted by close"), "{error}");
        closing.await.unwrap();
        assert!(!server.is_connected(&Values::new()).await.unwrap());
        assert_eq!((fake.connects(), fake.count("tools/call")), (2, 1));
        assert_eq!(call(&server).await.unwrap().unwrap(), "ok");
        assert_eq!(fake.connects(), 3);
    })
    .await;
}

#[tokio::test]
async fn test_close_queued_behind_a_failed_attempt_prevents_recovery() {
    in_time(async {
        let gate = Gate::new();
        let door = gate.clone();
        let fake = fake().on_async("tools/call", move |_| {
            let door = door.clone();
            async move {
                door.pass().await;
                Err(McpError::Closed)
            }
        });
        let server = builder(&fake).build().unwrap();
        let calling = call(&server);
        gate.arrival().await;
        let closing = {
            let server = server.clone();
            tokio::spawn(async move { server.close().await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        // The end waits for the call that is open.
        assert!(!closing.is_finished());
        gate.open();
        let error = calling.await.unwrap().unwrap_err();
        assert!(error.message().contains("interrupted by close"), "{error}");
        closing.await.unwrap();
        assert!(!server.is_connected(&Values::new()).await.unwrap());
        assert_eq!((fake.connects(), fake.count("tools/call")), (1, 1));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn test_recovery_budget_covers_reconnect_and_discovery() {
    for limit in [Some(Duration::from_secs(5)), None] {
        let fake = fake();
        let server = builder(&fake).request_timeout(limit).build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        fake.next("tools/call", Err(McpError::Closed));
        let gate = Gate::new();
        fake.stop_connects(&gate);
        let calling = call(&server);
        gate.arrival().await;
        tokio::time::sleep(Duration::from_mins(1)).await;
        if limit.is_some() {
            let error = calling.await.unwrap().unwrap_err();
            assert!(error.message().contains("Timed out recovering"), "{error}");
            let cause = error.downcast_ref::<McpError>();
            assert!(matches!(cause, Some(McpError::TimedOut(_))));
            assert_eq!(fake.count("tools/call"), 1);
        } else {
            assert!(!calling.is_finished());
            gate.open();
            assert_eq!(calling.await.unwrap().unwrap(), "ok");
        }
    }
}

/// The parts of a list with two pages.
fn page(kind: &str, name: &str, next: Option<&str>) -> serde_json::Value {
    let item = json!({"name": name, "inputSchema": {"type": "object", "properties": {}}});
    json!({kind: [item], "nextCursor": next})
}

#[tokio::test]
async fn test_discovery_restarts_all_pages_after_connection_replacement() {
    for (method, kind) in [("tools/list", "tools"), ("prompts/list", "prompts")] {
        let fake = FakeServer::new()
            .with_pages(method, vec![vec![tool("new_head")], vec![tool("new_tail")]]);
        fake.next(method, Ok(page(kind, "old_head", Some("page-2"))));
        fake.next(method, Err(McpError::Closed));
        let server = builder(&fake).build().unwrap();
        let tools = server.tools(&Values::new(), None).await.unwrap();
        // No item of the first connection stays, and the cursor of the first one goes to no other.
        assert_eq!(names(&tools), ["new_head", "new_tail"]);
        let pages: Vec<_> = fake.seen(method).into_iter().collect();
        let pages: Vec<_> = pages
            .iter()
            .map(|page| (page.link, page.params.get("cursor").is_some()))
            .collect();
        assert_eq!(pages, [(1, false), (1, true), (2, false), (2, true)]);
    }
}

#[tokio::test]
async fn test_discovery_replacement_restart_is_bounded_and_keeps_previous_catalog() {
    for (method, kind) in [("tools/list", "tools"), ("prompts/list", "prompts")] {
        let fake = FakeServer::new();
        fake.next(method, Ok(page(kind, "previous", None)));
        let server = builder(&fake).build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        for _ in 0..2 {
            fake.next(method, Ok(page(kind, "head", Some("page-2"))));
            fake.next(method, Err(McpError::Closed));
        }
        let error = server.reload(&Values::new()).await.unwrap_err();
        assert!(error.message().contains("connection lost"), "{error}");
        assert_eq!(fake.connects(), 2);
        let known = server.remote_tools(&Values::new()).await.unwrap();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].remote_name(), "previous");
    }
}

#[tokio::test(start_paused = true)]
async fn test_configured_discovery_reloads_tools_when_prompt_recovery_replaces_connection() {
    let fake = FakeServer::new();
    // Each connection has other names, as after a new version of the server.
    let (tools, prompts) = (fake.clone(), fake.clone());
    let name = |fake: &FakeServer, kind: &str| format!("session_{}_{kind}", fake.connects());
    let fake = fake
        .on("tools/list", move |_| {
            Ok(json!({"tools": [tool(&name(&tools, "tool"))]}))
        })
        .on("prompts/list", move |_| {
            Ok(json!({"prompts": [prompt(&name(&prompts, "prompt"))]}))
        });
    let server = builder(&fake).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    fake.next("tools/call", Err(McpError::Closed));
    fake.next("prompts/list", Err(McpError::Closed));
    assert_eq!(call(&server).await.unwrap().unwrap(), "ok");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fake.connects(), 3);
    let tools = server.tools(&Values::new(), None).await.unwrap();
    assert_eq!(names(&tools), ["session_3_tool", "session_3_prompt"]);
}

#[tokio::test]
async fn test_simultaneous_connection_failures_share_one_recovery() {
    in_time(async {
        let gate = Gate::new();
        let door = gate.clone();
        let fake = fake();
        let other = fake.clone();
        let fake = fake.on_async("tools/call", move |_| {
            let (door, is_first) = (door.clone(), other.connects() == 1);
            async move {
                door.pass().await;
                if is_first {
                    return Err(McpError::Closed);
                }
                Ok(crate::support::fake::text_result("ok"))
            }
        });
        let server = builder(&fake).build().unwrap();
        let (first, second) = (call(&server), call(&server));
        gate.arrival().await;
        gate.arrival().await;
        gate.open();
        assert_eq!(first.await.unwrap().unwrap(), "ok");
        assert_eq!(second.await.unwrap().unwrap(), "ok");
        assert_eq!(fake.connects(), 2);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn test_liveness_failure_during_recovery_discovery_recovers_the_replacement_connection() {
    let fake = fake();
    let server = builder(&fake).load_prompts(false).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    fake.next("tools/call", Err(McpError::Closed));
    // The lists of the second connection fail too.
    fake.next("tools/list", Err(McpError::Closed));
    assert_eq!(call(&server).await.unwrap().unwrap(), "ok");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(fake.connects(), 3);
    let tools = server.tools(&Values::new(), None).await.unwrap();
    assert_eq!(names(&tools), ["record"]);
}

#[tokio::test]
async fn test_cancelling_recovery_propagates_and_releases_the_exclusive_barrier() {
    in_time(async {
        let fake = fake();
        let server = builder(&fake).build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        fake.next("tools/call", Err(McpError::Closed));
        let gate = Gate::new();
        fake.stop_connects(&gate);
        let calling = call(&server);
        gate.arrival().await;
        calling.abort();
        assert!(calling.await.unwrap_err().is_cancelled());
        gate.open();
        assert_eq!(call(&server).await.unwrap().unwrap(), "ok");
        assert_eq!(fake.count("tools/call"), 2);
    })
    .await;
}
