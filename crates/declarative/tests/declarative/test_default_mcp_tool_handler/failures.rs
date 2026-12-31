use std::error::Error as _;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_declarative::{DefaultMcpToolHandler, McpToolHandler as _, McpToolInvocation};
use agent_framework_mcp::{McpError, McpServer};
use agent_framework_testkit::{Logs, in_time};
use serde_json::json;

use super::{all_ended, remember};
use crate::support::mcp::{McpSite, error, result};
use crate::support::site::Reply;

/// The error of a call of `remember` that has no result.
async fn fails(handler: &DefaultMcpToolHandler, call: McpToolInvocation) -> Error {
    let result = in_time(handler.invoke_tool(call)).await;
    result.expect_err("the call must fail")
}

/// The cause of the crate for MCP.
fn cause(error: &Error) -> &McpError {
    let source = error.source().expect("the error must have a cause");
    source.downcast_ref().expect("the cause must be of MCP")
}

#[tokio::test]
async fn test_connection_errors_clean_up_and_propagate() {
    let refused = McpSite::with(|body| {
        (body["method"] == "initialize").then(|| Some(error(body, -32603, "MCP error")))
    });
    let broken = McpSite::with(|_| Some(Some(Reply::new(500, &[], "down"))));
    for site in [refused.await, broken.await] {
        let error = fails(&site.handler(), remember(&site.url())).await;
        cause(&error);
        assert_eq!(site.sent("tools/call").len(), 0);
        assert_eq!(site.open_sessions(), 0);
    }
    // Nobody listens there.
    let closed = "http://127.0.0.1:1";
    let handler = DefaultMcpToolHandler::to([closed]).unwrap();
    cause(&fails(&handler, remember(closed)).await);
    let mut call = remember(closed);
    call.headers = vec![("wrong name".to_owned(), "secret".to_owned())];
    let error = fails(&handler, call).await;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(!error.to_string().contains("secret"), "{error}");
}

#[tokio::test]
async fn test_remote_tool_error_returns_error_result() {
    let site = McpSite::with(|body| {
        (body["method"] == "tools/call").then(|| {
            let parts = json!([{"type": "text", "text": "tool error"}]);
            Some(result(body, &json!({"content": parts, "isError": true})))
        })
    })
    .await;
    let result = in_time(site.handler().invoke_tool(remember(&site.url()))).await;
    let result = result.unwrap();
    assert_eq!(result.error.as_deref(), Some("tool error"));
    assert_eq!(result.outputs[0].as_text(), Some("Error: tool error"));
    assert_eq!(site.open_sessions(), 0);
}

#[tokio::test]
async fn test_call_transport_errors_clean_up_and_propagate() {
    let protocol = McpSite::with(|body| {
        (body["method"] == "tools/call").then(|| Some(error(body, -32603, "MCP error")))
    });
    let broken = McpSite::with(|body| {
        (body["method"] == "tools/call").then(|| Some(Reply::new(500, &[], "down")))
    });
    for site in [protocol.await, broken.await] {
        let error = fails(&site.handler(), remember(&site.url())).await;
        cause(&error);
        assert_eq!(site.open_sessions(), 0);
    }
}

#[tokio::test]
async fn test_cancellation_cleans_up_and_propagates() {
    for stage in ["tools/list", "tools/call"] {
        let site = McpSite::with(move |body| (body["method"] == stage).then_some(None)).await;
        let (handler, call) = (site.handler(), remember(&site.url()));
        let task = tokio::spawn(async move { handler.invoke_tool(call).await });
        let started = async {
            while site.sent(stage).is_empty() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        in_time(started).await;
        assert_eq!(site.open_sessions(), 1);
        task.abort();
        assert!(in_time(task).await.unwrap_err().is_cancelled());
        // Nobody waits any more, and the session ends all the same.
        all_ended(&site).await;
    }
}

/// A server that does not answer to the end of a session changes no result, and the wait for it is short.
#[tokio::test(start_paused = true)]
async fn test_cleanup_error_does_not_replace_invocation_outcome() {
    use crate::support::link::Silent;

    for fails in [false, true] {
        let logs = Logs::start();
        let handler = DefaultMcpToolHandler::to_any_server().choose_server(move |_| async move {
            Ok(Some(McpServer::from_connector(
                "own",
                Arc::new(Silent::new(fails)),
            )))
        });
        let result = handler
            .invoke_tool(remember("https://mcp.example/api"))
            .await;
        assert_eq!(result.is_err(), fails);
        assert_eq!(logs.warnings().len(), 1);
    }
}

#[tokio::test]
async fn test_provider_failure_propagates_without_constructing_tool() {
    let site = McpSite::start().await;
    let handler = site
        .handler()
        .choose_server(|_| async { Err(Error::other("provider failed")) });
    let error = fails(&handler, remember(&site.url())).await;
    assert_eq!(error.to_string(), "provider failed");
    assert_eq!(site.site.got().len(), 0);
}
