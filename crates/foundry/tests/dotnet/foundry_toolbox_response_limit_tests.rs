//! `FoundryToolboxResponseLimitTests.cs`: an answer of a toolbox has a limit.

use std::num::NonZeroUsize;

use agent_framework_core::ToolError;
use agent_framework_core::types::Error;
use agent_framework_foundry::toolbox::{FoundryToolbox, ToolboxSet};
use agent_framework_mcp::McpError;
use serde_json::{Value, json};

use crate::mcp_http::{Request, Response};
use crate::toolboxes::{Remote, invoke, of};

const LIMIT: usize = 1024;

fn limited(remote: &Remote) -> FoundryToolbox {
    let limit = NonZeroUsize::new(LIMIT).unwrap();
    let toolbox = remote.builder();
    let toolbox = toolbox.server(move |server| server.max_response_bytes(limit));
    toolbox.build().unwrap()
}

/// The result as one JSON text, or as a stream of events.
fn respond(request: &Request, result: Value, is_stream: bool) -> Response {
    let mut response = request.result(result);
    if is_stream {
        response.headers = vec![("content-type".into(), "text/event-stream".into())];
        response.body = format!("event: message\ndata: {}\n\n", response.body);
    }
    response
}

fn text(length: usize) -> Value {
    json!({"content": [{"type": "text", "text": "a".repeat(length)}]})
}

/// The SDK stops to read an event that is too large, but it says only that the stream ended.
fn is_limit(error: &Error, is_stream: bool) -> bool {
    match error.downcast_ref::<McpError>() {
        Some(McpError::TooLarge { limit }) => *limit == LIMIT,
        Some(McpError::Lost) => is_stream,
        Some(McpError::Other(text)) => is_stream && text.starts_with("connection closed"),
        _ => false,
    }
}

/// The toolbox is left out when the answer to this method is too large.
async fn is_left_out(method: &'static str, later: &[&str]) {
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        remote.answer(method, move |request| {
            let pad = "a".repeat(LIMIT);
            let result = json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": pad, "version": "1"},
                "tools": [{"name": "a", "description": pad, "inputSchema": {"type": "object"}}],
            });
            respond(request, result, is_stream)
        });
        let toolbox = limited(&remote);
        let ann = of("ann", "1");
        let answer = ToolboxSet::new([toolbox.clone()]).open(&ann).await;
        assert_eq!((answer.tools.len(), answer.consents.len()), (0, 0));
        for method in later {
            assert_eq!(remote.http.calls(method).len(), 0, "{method}");
        }
        let error = toolbox.connect(&ann).await.unwrap_err();
        assert!(is_limit(&error, is_stream), "{error:?}");
    }
}

#[tokio::test]
async fn resolve_async_oversized_discover_response_rejects_toolbox_async() {
    is_left_out("server/discover", &["initialize", "tools/list"]).await;
}

#[tokio::test]
async fn resolve_async_oversized_initialize_response_rejects_toolbox_async() {
    is_left_out("initialize", &["tools/list"]).await;
}

#[tokio::test]
async fn resolve_async_oversized_tools_list_response_rejects_toolbox_async() {
    is_left_out("tools/list", &[]).await;
}

#[tokio::test]
async fn invoke_tool_async_oversized_tool_call_response_is_rejected_async() {
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        let ann = of("ann", "1");
        let tools = limited(&remote).tools(&ann, None).await.unwrap();
        for (length, is_allowed) in [(LIMIT / 2, true), (LIMIT, false)] {
            remote.answer("tools/call", move |request| {
                respond(request, text(length), is_stream)
            });
            match invoke(&tools[0], &ann).await {
                Ok(_) => assert!(is_allowed),
                Err(ToolError::Failed(error)) => {
                    assert!(is_limit(&error, is_stream) && !is_allowed, "{error:?}");
                }
                Err(other) => panic!("{other:?}"),
            }
        }
    }
}

#[tokio::test]
async fn invoke_tool_async_multi_event_sse_within_per_event_limit_succeeds_async() {
    for line_end in ["\n", "\r\n", "\r"] {
        let remote = Remote::start().await;
        let ann = of("ann", "1");
        let tools = limited(&remote).tools(&ann, None).await.unwrap();
        remote.answer("tools/call", move |request| {
            let mut response = respond(request, text(LIMIT / 2), true);
            let progress = json!({
                "jsonrpc": "2.0",
                "method": "notifications/message",
                "params": {"level": "info", "data": "p".repeat(LIMIT / 2)},
            });
            let more = format!("event: message\ndata: {progress}\n\n").repeat(4);
            response.body = (more + &response.body).replace('\n', line_end);
            assert!(response.body.len() > LIMIT);
            response
        });
        invoke(&tools[0], &ann).await.unwrap();
    }
}
