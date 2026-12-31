//! What the ready handler refuses before it contacts a server.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::ErrorKind;
use agent_framework_declarative::{DefaultMcpToolHandler, McpToolHandler as _, McpToolInvocation};
use agent_framework_testkit::in_time;

use crate::support::http::pairs;

const URL: &str = "https://example.com/mcp";

fn call(url: &str, tool: &str) -> McpToolInvocation {
    McpToolInvocation::new(url, tool)
}

/// Refuses the call before the program makes a server for it.
async fn refuses(servers: &[&str], invocation: McpToolInvocation) -> String {
    let made = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&made);
    let handler = DefaultMcpToolHandler::to(servers).unwrap();
    let handler = handler.choose_server(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
        async { Ok(None) }
    });
    let error = in_time(handler.invoke_tool(invocation)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert_eq!(made.load(Ordering::SeqCst), 0);
    error.to_string()
}

#[tokio::test]
async fn invoke_tool_async_with_invalid_header_should_reject_before_client_creation_async() {
    for sign in ["\r", "\n", "\0"] {
        for (name, value) in [
            (format!("X-Test{sign}"), "value".to_owned()),
            ("X-Test".to_owned(), format!("secret{sign}")),
        ] {
            let mut invocation = call(URL, "ping");
            invocation.headers = pairs(&[(&name, &value)]);
            let error = refuses(&["https://example.com"], invocation).await;
            assert!(
                error.contains("X-Test") && !error.contains("secret"),
                "{error}"
            );
        }
    }
}

#[tokio::test]
async fn invoke_tool_async_without_allowed_hosts_should_reject_before_client_creation_async() {
    for tool in ["ping", "tools/list"] {
        let error = refuses(&[], call(URL, tool)).await;
        assert!(error.contains("does not allow"), "{error}");
    }
}

#[tokio::test]
async fn invoke_tool_async_with_unlisted_destination_should_reject_before_client_creation_async() {
    for url in [
        "https://other.example/mcp",
        "https://sub.example.com/mcp",
        "https://example.com.other.example/mcp",
        "https://example.com:8443/mcp",
        "http://example.com/mcp",
        "https://example.com@other.example/mcp",
    ] {
        let error = refuses(&["https://example.com"], call(url, "ping")).await;
        assert!(error.contains("does not allow"), "{error}");
    }
}

#[tokio::test]
async fn invoke_tool_async_with_host_header_should_reject_before_client_creation_async() {
    for name in ["Host", "hOsT", "Content-Length"] {
        let mut invocation = call(URL, "ping");
        invocation.headers = pairs(&[(name, "other.example")]);
        let error = refuses(&["https://example.com"], invocation).await;
        assert!(error.contains("the headers Host"), "{error}");
    }
}

#[test]
fn constructor_with_invalid_allowed_host_should_throw() {
    for server in [
        "",
        " ",
        "example.com",
        "https://example.com/path",
        "https://*.example.com",
        "https://example.com:0",
        "https://example.com:65536",
        "https://example.com:invalid",
    ] {
        assert!(DefaultMcpToolHandler::to([server]).is_err(), "{server}");
    }
}
