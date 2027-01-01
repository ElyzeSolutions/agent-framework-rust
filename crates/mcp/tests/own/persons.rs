//! One server and many persons.

use std::num::NonZeroUsize;
use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ToolContext, Values};
use agent_framework_mcp::McpServer;
use serde_json::json;

use crate::support::fake::{FakeServer, text_result, tool, tool_with};
use crate::support::gate::Gate;
use crate::support::{names, run_with};
use crate::{run_of, settle, sign_in, token};

fn server(fake: &FakeServer, people: usize) -> McpServer {
    let builder = fake.builder().credentials(sign_in());
    let people = NonZeroUsize::new(people).unwrap();
    builder.max_people(people).build().unwrap()
}

async fn call(server: &McpServer, values: &Values) {
    let result = server.call_tool("a", JsonMap::new(), values).await;
    result.unwrap();
}

/// How many connections are open.
fn open(fake: &FakeServer) -> usize {
    let log = fake.log();
    let closed = log.iter().filter(|line| line.starts_with("close "));
    fake.connects() - closed.count()
}

#[tokio::test]
async fn a_new_token_of_the_same_person_keeps_the_connection_and_the_lists() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = server(&fake, 8);
    for token in ["ann-1", "ann-2", "ann-3"] {
        let values = run_of(token);
        assert_eq!(names(&server.tools(&values, None).await.unwrap()), ["a"]);
        call(&server, &values).await;
    }
    assert_eq!((fake.connects(), fake.count("tools/list")), (1, 1));
    let seen = fake.seen("tools/call");
    let tokens: Vec<_> = seen.iter().map(|seen| token(&seen.headers)).collect();
    assert_eq!(tokens, ["ann-1", "ann-2", "ann-3"]);
}

#[tokio::test]
async fn a_tool_uses_the_sign_in_of_the_run_that_calls_it() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = server(&fake, 8);
    // A list that one person got is used in the run of another one, for example from a cache of the program.
    let tools = server.tools(&run_of("ann-1"), None).await.unwrap();
    let context = ToolContext {
        values: run_of("ben-1"),
        ..ToolContext::default()
    };
    run_with(&tools[0], json!({}), context).await.unwrap();
    let seen = fake.seen("tools/call");
    assert_eq!(token(&seen[0].headers), "ben-1");
    assert_eq!(seen[0].link, 2);
}

#[tokio::test]
async fn the_person_who_waits_longest_gives_the_place() {
    let fake = FakeServer::new().with_tools([tool("a")]);
    let server = server(&fake, 2);
    for token in ["ann-1", "ben-1", "ann-1", "cat-1"] {
        call(&server, &run_of(token)).await;
    }
    settle().await;
    assert_eq!((fake.connects(), open(&fake)), (3, 2));
    // Ann is still connected, Ben is not.
    call(&server, &run_of("ann-1")).await;
    assert_eq!(fake.connects(), 3);
    call(&server, &run_of("ben-1")).await;
    assert_eq!(fake.connects(), 4);
}

#[tokio::test]
async fn an_open_call_keeps_its_connection_and_the_limit_holds_again_later() {
    let gate = Gate::new();
    let door = gate.clone();
    let fake = FakeServer::new().on_async("tools/call", move |_| {
        let door = door.clone();
        async move {
            door.pass().await;
            Ok(text_result("ok"))
        }
    });
    let server = Arc::new(server(&fake, 2));
    let mut calls = Vec::new();
    for token in ["ann-1", "ben-1", "cat-1", "dan-1", "eve-1"] {
        let server = Arc::clone(&server);
        calls.push(tokio::spawn(
            async move { call(&server, &run_of(token)).await },
        ));
        gate.arrival().await;
    }
    settle().await;
    assert_eq!(open(&fake), 5, "nobody loses a call");
    gate.open();
    for call in calls {
        call.await.unwrap();
    }
    settle().await;
    assert_eq!(open(&fake), 2, "nobody new has to come for it");
    call(&server, &run_of("fay-1")).await;
    settle().await;
    assert_eq!(open(&fake), 2);
}

#[tokio::test]
async fn many_persons_at_the_same_time_keep_their_own_tokens() {
    const TOKENS: [&str; 6] = ["ann-1", "ben-1", "cat-1", "dan-1", "eve-1", "fay-1"];
    let schema = json!({"type": "object", "properties": {"who": {"type": "string"}}});
    let fake = FakeServer::new().with_tools([tool_with("a", schema)]);
    let server = server(&fake, 3);
    let calls = (0..60).map(|index| {
        let server = server.clone();
        async move {
            let token = TOKENS[index % TOKENS.len()];
            let arguments = crate::support::object(json!({"who": token}));
            let result = server.call_tool_raw("a", arguments, &run_of(token)).await;
            result.unwrap();
        }
    });
    futures_util::future::join_all(calls).await;
    let seen = fake.seen("tools/call");
    assert_eq!(seen.len(), 60);
    for seen in seen {
        assert_eq!(seen.params["arguments"]["who"], token(&seen.headers));
    }
}
