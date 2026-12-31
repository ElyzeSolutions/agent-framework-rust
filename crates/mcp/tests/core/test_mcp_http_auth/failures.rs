//! A start that fails or that nobody waits for any more.

use agent_framework_core::Values;
use agent_framework_mcp::{McpError, McpServer};
use serde_json::json;

use super::support::{
    Settings, check_sessions, ends, in_time, person, record, server, strict_server, tokens,
};
use crate::support::fake::{FakeServer, tool};
use crate::support::gate::Gate;
use crate::support::http::{HttpServer, legacy_start};
use crate::support::names;

#[tokio::test]
async fn test_transport_failure_cleans_up_hooks_and_owned_client() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    let values = person("invalid-token");
    let error = server.connect(&values).await.unwrap_err();
    let cause = error.downcast_ref::<McpError>();
    assert!(
        matches!(cause, Some(McpError::SignInNeeded { .. })),
        "{error}"
    );
    assert!(!server.is_connected(&values).await.unwrap());
}

#[tokio::test]
async fn test_failed_identity_reconnect_discards_the_previous_session() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    server.connect(&Values::new()).await.unwrap();
    let rejected = person("rejected-token");
    record(&server, &rejected, "x").await.unwrap_err();
    assert!(!server.is_connected(&rejected).await.unwrap());
    let known = server.remote_tools(&rejected).await.unwrap();
    assert!(known.is_empty());
    check_sessions(&remote);
    // The first person has the own connection, so the failure of somebody else changes nothing.
    assert!(server.is_connected(&Values::new()).await.unwrap());
    let answer = record(&server, &Values::new(), "y").await;
    assert_eq!(answer.unwrap(), "token-a");
}

#[tokio::test]
async fn test_cancelled_identity_switch_keeps_the_existing_session_bound() {
    in_time(async {
        let settings = Settings::default();
        let remote = settings.start().await;
        let server = server(&remote);
        let before = server.tools(&Values::new(), None).await.unwrap();
        let gate = settings.stop(&["initialize"]);
        let changing = {
            let server = server.clone();
            tokio::spawn(async move { server.connect(&person("token-b")).await })
        };
        gate.arrival().await;
        changing.abort();
        assert!(changing.await.unwrap_err().is_cancelled());
        gate.open();
        assert!(server.is_connected(&Values::new()).await.unwrap());
        let after = server.tools(&Values::new(), None).await.unwrap();
        assert_eq!(names(&after), names(&before));
        let answer = record(&server, &person("token-b"), "x").await;
        assert_eq!(answer.unwrap(), "token-b");
        check_sessions(&remote);
    })
    .await;
}

#[tokio::test]
async fn test_discovery_failure_cleans_up_resources() {
    for method in ["tools/list", "prompts/list"] {
        let fake = FakeServer::new().with_tools([tool("record")]);
        fake.next(method, Err(McpError::rpc(-32603, "discovery failed")));
        let server = fake.server();
        let error = server.connect(&Values::new()).await.unwrap_err();
        assert!(error.message().contains("discovery failed"), "{error}");
        // No part of the lists is there, also not the one that worked.
        assert!(
            server
                .remote_tools(&Values::new())
                .await
                .unwrap()
                .is_empty()
        );
        let tools = server.tools(&Values::new(), None).await.unwrap();
        assert_eq!(names(&tools), ["record"]);
    }
}

#[tokio::test]
async fn test_discovery_failure_retry_starts_a_fresh_session() {
    for method in ["tools/list", "prompts/list"] {
        let failures = std::sync::Mutex::new(0);
        let remote = HttpServer::start(move |request| {
            if request.rpc() == "initialize" {
                return request.result(json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}, "prompts": {}},
                    "serverInfo": {"name": "test", "version": "1"},
                }));
            }
            if let Some(start) = legacy_start(request) {
                return start;
            }
            let mut failures = failures.lock().unwrap();
            let is_page = request.body["params"].get("cursor").is_some();
            if request.rpc() == method && is_page && *failures < 2 {
                *failures += 1;
                return request.error(-32603, "discovery failed");
            }
            let is_partial = *failures < 2;
            let name = if is_partial { "partial" } else { "record" };
            let item = json!({"name": name, "inputSchema": {"type": "object"}});
            let key = request.rpc().trim_end_matches("/list");
            let mut page = json!({key: [item]});
            if request.rpc() == method && is_partial {
                page["nextCursor"] = "next-page".into();
            }
            request.result(page)
        })
        .await;
        let builder = McpServer::http("discovery", remote.url());
        let server = builder.load_prompts(method == "prompts/list");
        let server = server.build().unwrap();
        let values = Values::new();
        for _ in 0..2 {
            let error = server.connect(&values).await.unwrap_err();
            assert!(error.message().contains("discovery failed"), "{error}");
            assert!(server.remote_tools(&values).await.unwrap().is_empty());
        }
        let tools = server.tools(&values, None).await.unwrap();
        assert!(names(&tools).iter().all(|name| name.starts_with("record")));
        // The connection is good. Only the list failed, so the next try does not open another one.
        assert_eq!(remote.calls("initialize").len(), 1);
    }
}

#[tokio::test]
async fn test_cancelled_connect_caller_releases_abandoned_resources() {
    for method in ["initialize", "tools/list", "prompts/list"] {
        in_time(async {
            let settings = Settings::default();
            let gate = settings.stop(&[method]);
            let remote = settings.start().await;
            let server = server(&remote);
            let calling = {
                let server = server.clone();
                tokio::spawn(async move { server.connect(&Values::new()).await })
            };
            gate.arrival().await;
            calling.abort();
            assert!(calling.await.unwrap_err().is_cancelled());
            gate.open();
            // The next use works, and the end releases the session at the server.
            assert_eq!(
                record(&server, &Values::new(), "x").await.unwrap(),
                "token-a"
            );
            server.close().await;
            assert!(!server.is_connected(&Values::new()).await.unwrap());
            assert!(ends(&remote) >= 1);
            check_sessions(&remote);
        })
        .await;
    }
}

#[tokio::test]
async fn test_cancelled_queued_connect_does_not_start_transport() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    let values = Values::new();
    drop(server.connect(&values));
    tokio::task::yield_now().await;
    assert!(remote.seen().is_empty());
}

#[tokio::test]
async fn test_abandoned_connect_is_cleaned_before_next_caller() {
    in_time(async {
        let settings = Settings::default();
        let gate = settings.stop(&["tools/list"]);
        let remote = settings.start().await;
        let server = server(&remote);
        let calling = {
            let server = server.clone();
            tokio::spawn(async move { server.connect(&Values::new()).await })
        };
        gate.arrival().await;
        calling.abort();
        assert!(calling.await.unwrap_err().is_cancelled());
        let values = Values::new();
        let next = server.connect(&values);
        gate.open();
        next.await.unwrap();
        let tools = server.tools(&values, None).await.unwrap();
        assert_eq!(names(&tools), ["record", "token-a-only"]);
    })
    .await;
}

#[tokio::test]
async fn test_failed_connect_releases_the_seeded_credential() {
    let remote = Settings::default().start().await;
    let server = strict_server(&remote);
    let error = server.connect(&person("token-rejected")).await.unwrap_err();
    assert!(!error.to_string().contains("token-rejected"));
    let seen = remote.seen().len();
    let error = server.connect(&Values::new()).await.unwrap_err();
    assert!(error.message().contains("'credential'"), "{error}");
    assert_eq!(remote.seen().len(), seen);
    assert!(tokens(&remote, "tools/list").is_empty());
}

#[tokio::test]
async fn test_failed_discovery_preserves_caller_supplied_session() {
    for method in ["tools/list", "prompts/list"] {
        let fake = FakeServer::new().with_tools([tool("record")]);
        let server = fake.over_given_link().build().unwrap();
        fake.next(method, Err(McpError::rpc(-32603, "discovery failed")));
        server.connect(&Values::new()).await.unwrap_err();
        assert!(!fake.log().contains(&"close 1".into()), "{:?}", fake.log());
        let tools = server.tools(&Values::new(), None).await.unwrap();
        assert_eq!(names(&tools), ["record"]);
        server.close().await;
        assert!(!fake.log().contains(&"close 1".into()), "{:?}", fake.log());
        assert_eq!(fake.connects(), 1);
    }
}

#[tokio::test]
async fn test_cancelled_borrowed_session_caller_can_retry() {
    in_time(async {
        let gate = Gate::new();
        let door = gate.clone();
        let fake = FakeServer::new().on_async("tools/list", move |_| {
            let door = door.clone();
            async move {
                door.pass().await;
                Ok(json!({"tools": [tool("record")]}))
            }
        });
        let server = fake.over_given_link().build().unwrap();
        let calling = {
            let server = server.clone();
            tokio::spawn(async move { server.connect(&Values::new()).await })
        };
        gate.arrival().await;
        calling.abort();
        assert!(calling.await.unwrap_err().is_cancelled());
        gate.open();
        let tools = server.tools(&Values::new(), None).await.unwrap();
        assert_eq!(names(&tools), ["record"]);
        assert_eq!(fake.connects(), 1);
    })
    .await;
}
