//! Work that nobody waits for any more.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_core::{StopToken, ToolContext, ToolError, Values};
use agent_framework_mcp::{McpError, McpServer, OnDemand, TaskOptions};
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

#[tokio::test(start_paused = true)]
async fn work_that_the_server_began_never_starts_a_second_time() {
    let task = json!({
        "resultType": "task", "taskId": "task-1", "status": "working", "pollIntervalMs": 10,
        "createdAt": "2026-01-01T00:00:00Z", "lastUpdatedAt": "2026-01-01T00:00:00Z",
    });
    let question = json!({
        "resultType": "input_required",
        "inputRequests": {"q": {"method": "roots/list"}},
        "requestState": "state",
    });
    // The connection ends after the first answer. The next request finds out before it goes out.
    for first in [task, question] {
        let fake = FakeServer::new();
        let ends = fake.clone();
        let fake = fake.on("tools/call", move |_| {
            ends.drop_links();
            Ok(first.clone())
        });
        let server = fake.builder().tasks(TaskOptions::default());
        let server = server.build().unwrap();
        let values = Values::new();
        let call = in_time(server.call_tool("a", JsonMap::new(), &values));
        let error = call.await.unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&McpError::Lost));
        // A second request is a poll or an answer over the same connection, never a new start over another one.
        let calls = fake.seen("tools/call");
        assert!(calls.iter().all(|seen| seen.link == 1));
    }
}

#[tokio::test]
async fn a_stop_ends_the_tools_that_load_others() {
    let gate = Gate::new();
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = fake.builder().on_demand(OnDemand::default());
    let server = server.build().unwrap();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    fake.drop_links();
    fake.stop_connects(&gate);
    let stop = StopToken::new();
    let context = ToolContext {
        stop: stop.clone(),
        ..ToolContext::default()
    };
    let list = crate::support::find(&tools, "list_mcp_tools").clone();
    let run =
        tokio::spawn(async move { crate::support::run_with(&list, json!({}), context).await });
    gate.arrival().await;
    stop.stop("enough");
    let ToolError::Failed(error) = in_time(run).await.unwrap().unwrap_err() else {
        panic!("another error");
    };
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

/// Starts a call that waits at the door, and stops to wait for the end of the server.
async fn close_and_go_away(server: &McpServer, gate: &Gate) -> tokio::task::JoinHandle<()> {
    let call = {
        let server = server.clone();
        tokio::spawn(async move {
            let values = Values::new();
            let call = server.call_tool("a", JsonMap::new(), &values);
            call.await.unwrap();
        })
    };
    in_time(gate.arrival()).await;
    tokio::select! {
        biased;
        () = server.close() => panic!("close must wait for the call"),
        () = settle() => {}
    }
    call
}

fn closes(fake: &FakeServer) -> Vec<String> {
    let log = fake.log().into_iter();
    log.filter(|line| line.starts_with("close ")).collect()
}

#[tokio::test]
async fn a_link_closes_after_its_call_also_when_nobody_waits_for_it() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let server = fake.server();
    let call = close_and_go_away(&server, &gate).await;
    assert!(closes(&fake).is_empty(), "the call still runs");
    gate.open();
    in_time(call).await.unwrap();
    settle().await;
    assert_eq!(closes(&fake), ["close 1"]);
}

#[tokio::test]
async fn a_second_close_waits_for_the_first_one() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let server = fake.server();
    let call = close_and_go_away(&server, &gate).await;
    let second = {
        let server = server.clone();
        tokio::spawn(async move { server.close().await })
    };
    settle().await;
    assert!(!second.is_finished(), "the call still runs");
    gate.open();
    in_time(second).await.unwrap();
    assert_eq!(closes(&fake), ["close 1"]);
    in_time(call).await.unwrap();
}

/// A program can use the server again while the old link waits for its last call.
#[tokio::test]
async fn the_end_of_an_old_link_leaves_the_new_one_alone() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let server = fake.server();
    let call = close_and_go_away(&server, &gate).await;
    let values = Values::new();
    let again = server.call_tool("a", JsonMap::new(), &values);
    in_time(again).await.unwrap();
    gate.open();
    in_time(call).await.unwrap();
    settle().await;
    assert_eq!(closes(&fake), ["close 1"]);
    assert!(server.is_connected(&values).await.unwrap());
    in_time(server.close()).await;
    assert_eq!(closes(&fake), ["close 1", "close 2"]);
}

/// The first person has a call that does not end. The other connections must not wait for it.
#[tokio::test]
async fn one_slow_person_does_not_keep_the_other_links_open() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let server = fake.builder().credentials(crate::sign_in());
    let server = server.build().unwrap();
    let call = {
        let server = server.clone();
        tokio::spawn(async move {
            let values = crate::run_of("ann-1");
            let call = server.call_tool("a", JsonMap::new(), &values);
            call.await.unwrap();
        })
    };
    in_time(gate.arrival()).await;
    for token in ["ben-1", "cat-1"] {
        server.connect(&crate::run_of(token)).await.unwrap();
    }
    tokio::select! {
        biased;
        () = server.close() => panic!("close must wait for the call"),
        () = settle() => {}
    }
    let mut closed = closes(&fake);
    closed.sort();
    assert_eq!(closed, ["close 2", "close 3"]);
    gate.open();
    in_time(call).await.unwrap();
    settle().await;
    assert_eq!(closes(&fake).len(), 3);
}

#[tokio::test]
async fn a_server_that_says_goodbye_is_not_asked_again() {
    let gate = Gate::new();
    let fake = slow("tools/call", &gate);
    let server = fake.server();
    let call = close_and_go_away(&server, &gate).await;
    fake.tell(agent_framework_mcp::Notice::ToolsChanged);
    gate.open();
    in_time(call).await.unwrap();
    settle().await;
    assert_eq!(fake.connects(), 1);
    assert_eq!(closes(&fake), ["close 1"]);
}
