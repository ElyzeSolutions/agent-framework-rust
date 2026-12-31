//! The end of a connection.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_mcp::McpServer;
use http::HeaderMap;

use super::support::{
    Settings, builder, ends, header, in_time, person, record, record_later, server, tokens, writes,
};
use crate::support::names;

#[tokio::test]
async fn test_http_transition_waits_for_active_requests() {
    in_time(async {
        let settings = Settings::default();
        let remote = settings.start().await;
        let server = server(&remote);
        server.connect(&Values::new()).await.unwrap();
        let gate = settings.stop(&["tools/call"]);
        let active = record_later(&server, Values::new(), "active");
        gate.arrival().await;
        let closing = {
            let server = server.clone();
            tokio::spawn(async move { server.close().await })
        };
        // Another person does not wait: this person has another connection.
        let other = record_later(&server, person("token-b"), "new");
        gate.arrival().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!closing.is_finished());
        assert_eq!(ends(&remote), 0);
        gate.open();
        assert_eq!(active.await.unwrap().unwrap(), "token-a");
        assert_eq!(other.await.unwrap().unwrap(), "token-b");
        closing.await.unwrap();
        assert_eq!(ends(&remote), 1);
        assert_eq!(writes(&remote, "token-a"), ["active"]);
        assert_eq!(writes(&remote, "token-b"), ["new"]);
        let tools = server.tools(&person("token-b"), None).await.unwrap();
        assert_eq!(names(&tools), ["record", "token-b-only"]);
    })
    .await;
}

#[tokio::test]
async fn test_cancelled_close_waiter_still_blocks_new_http_operations_until_teardown() {
    in_time(async {
        let settings = Settings::default();
        let remote = settings.start().await;
        let server = server(&remote);
        server.connect(&Values::new()).await.unwrap();
        let gate = settings.stop(&["DELETE"]);
        let closing = {
            let server = server.clone();
            tokio::spawn(async move { server.close().await })
        };
        gate.arrival().await;
        closing.abort();
        assert!(closing.await.unwrap_err().is_cancelled());
        // The old connection is over for all. A new call takes a new one.
        let answer = record(&server, &Values::new(), "after-close").await;
        assert_eq!(answer.unwrap(), "token-a");
        assert_eq!(remote.calls("initialize").len(), 2);
        gate.open();
    })
    .await;
}

#[tokio::test]
async fn test_owned_client_is_closed_after_successful_session() {
    let headers = || HeaderMap::from_iter([header("authorization", "token-a")]);
    for source in ["none", "static", "provider"] {
        let settings = Settings {
            is_public: true,
            ..Settings::default()
        };
        let remote = settings.start().await;
        let plain = McpServer::http("owned", remote.url());
        let builder = match source {
            "none" => plain,
            "static" => plain.headers(headers()),
            _ => builder(&remote),
        };
        let server = builder.build().unwrap();
        server.connect(&Values::new()).await.unwrap();
        server.close().await;
        assert!(!server.is_connected(&Values::new()).await.unwrap());
        let seen = remote.seen();
        let end = seen.iter().find(|request| request.method == "DELETE");
        let expected = (source != "none").then_some("token-a");
        assert_eq!(end.unwrap().header("authorization"), expected);
    }
}

#[tokio::test]
async fn test_cancelled_redundant_connect_keeps_existing_session() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    server.connect(&Values::new()).await.unwrap();
    let again = {
        let server = server.clone();
        tokio::spawn(async move { server.connect(&Values::new()).await })
    };
    again.abort();
    // It is over or it stopped. Both leave the connection as it was.
    let _ = again.await;
    server.connect(&Values::new()).await.unwrap();
    let answer = record(&server, &Values::new(), "x").await;
    assert_eq!(answer.unwrap(), "token-a");
    assert_eq!(tokens(&remote, "initialize"), ["token-a"]);
}

#[tokio::test]
async fn test_closing_another_tool_does_not_skip_inflight_request_hooks() {
    in_time(async {
        let settings = Settings::default();
        let remote = settings.start().await;
        let first = server(&remote);
        first.connect(&Values::new()).await.unwrap();
        let second = server(&remote);
        let gate = settings.stop(&["tools/call"]);
        let call = record_later(&second, person("token-b"), "x");
        gate.arrival().await;
        first.close().await;
        gate.open();
        assert_eq!(call.await.unwrap().unwrap(), "token-b");
        assert_eq!(tokens(&remote, "tools/call"), ["token-b"]);
    })
    .await;
}
