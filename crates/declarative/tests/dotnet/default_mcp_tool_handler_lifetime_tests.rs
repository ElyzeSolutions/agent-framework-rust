//! The sessions, limits and errors of the ready handler against a small server on this machine.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Content, Error};
use agent_framework_declarative::{
    DefaultMcpToolHandler, McpToolHandler as _, McpToolInvocation, McpToolResult,
};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::support::http::pairs;
use crate::support::mcp::{McpSite, result};
use crate::support::site::{Reply, Site};

fn ping(site: &McpSite) -> McpToolInvocation {
    McpToolInvocation::new(site.url(), "ping")
}

/// A server whose tools always give this result, as JSON or as an event.
async fn giving(answer: Value, is_event: bool) -> McpSite {
    McpSite::with(move |body| {
        if body["method"] != "tools/call" {
            return None;
        }
        let reply = result(body, &answer);
        if !is_event {
            return Some(Some(reply));
        }
        let message = json!({"jsonrpc": "2.0", "id": body["id"], "result": answer});
        let event = format!("event: message\ndata: {message}\n\n");
        let kind = [("content-type", "text/event-stream")];
        Some(Some(Reply::new(200, &kind, event)))
    })
    .await
}

async fn call(handler: &DefaultMcpToolHandler, site: &McpSite) -> Result<McpToolResult, Error> {
    in_time(handler.invoke_tool(ping(site))).await
}

fn texts(result: &McpToolResult) -> Vec<String> {
    result
        .outputs
        .iter()
        .filter_map(Content::as_text)
        .map(str::to_owned)
        .collect()
}

fn long(characters: usize) -> Value {
    json!({"content": [{"type": "text", "text": "a".repeat(characters)}]})
}

#[tokio::test]
async fn response_limits_oversized_tool_result_is_rejected_async() {
    for is_event in [false, true] {
        let site = giving(long(16 * 1024 * 1024 + 1), is_event).await;
        assert!(call(&site.handler(), &site).await.is_err());
        assert_eq!(site.open_sessions(), 0);
    }
}

/// .NET has one limit for a body and one for an event. Here one limit holds for both.
#[tokio::test]
async fn response_limits_configuration_applies_to_selected_response_type_async() {
    for is_event in [false, true] {
        let site = giving(long(1_024), is_event).await;
        for (limit, is_accepted) in [(512, false), (2_048, true)] {
            let limit = NonZeroUsize::new(limit).unwrap();
            let handler = site.handler().max_response_bytes(limit);
            assert_eq!(call(&handler, &site).await.is_ok(), is_accepted, "{limit}");
        }
    }
}

#[tokio::test]
async fn factory_redirect_response_does_not_contact_other_destination_async() {
    for status in [307, 308] {
        let other = McpSite::start().await;
        let target = other.url();
        let site = Site::start(move |_| Some(Reply::new(status, &[("location", &target)], "")));
        let site = site.await;
        let handler = DefaultMcpToolHandler::to([&site.url]).unwrap();
        let invocation = McpToolInvocation::new(&site.url, "ping");
        assert!(in_time(handler.invoke_tool(invocation)).await.is_err());
        assert_ne!(site.got().len(), 0);
        assert_eq!(other.site.got().len(), 0);
    }
}

#[tokio::test]
async fn tool_call_forwards_arguments_from_either_dictionary_shape_async() {
    let site = McpSite::start().await;
    *site.declared.lock().unwrap() = json!({"query": {}, "limit": {}});
    let mut invocation = McpToolInvocation::new(site.url(), "remember");
    let arguments = json!({"query": "gardening", "limit": 2});
    invocation.arguments = arguments.as_object().unwrap().clone();
    in_time(site.handler().invoke_tool(invocation))
        .await
        .unwrap();
    assert_eq!(site.arguments(), [arguments]);
}

/// The action writes `Error: ` before the text, or a sentence of its own when there is none.
/// An answer without content is the JSON text `null`, as in Python: the variable gets a blank.
#[tokio::test]
async fn tool_call_formats_error_text_or_returns_empty_success_async() {
    let link = json!({"type": "resource_link", "name": "Help", "uri": "https://mcp.example/help"});
    let text = |text: &str| json!({"type": "text", "text": text});
    let both = json!([text("Search unavailable"), link, text("Please retry.")]);
    let site = giving(json!({"isError": true, "content": both}), false).await;
    let error = call(&site.handler(), &site).await.unwrap().error.unwrap();
    assert!(error.contains("Search unavailable"), "{error}");
    assert!(error.contains("Please retry."), "{error}");

    let site = giving(json!({"isError": true, "content": [link]}), false).await;
    let error = call(&site.handler(), &site).await.unwrap().error;
    assert!(error.is_some());

    let site = giving(json!({"isError": false, "content": []}), false).await;
    let answer = call(&site.handler(), &site).await.unwrap();
    assert_eq!(
        (answer.error.as_deref(), texts(&answer).concat()),
        (None, "null".to_owned())
    );
}

#[tokio::test]
async fn unsupported_scheme_does_not_acquire_http_client_async() {
    let handler = DefaultMcpToolHandler::to_any_server();
    for url in [
        "ftp://mcp.example/api",
        "ws://mcp.example/api",
        "file:///bin/sh",
    ] {
        let invocation = McpToolInvocation::new(url, "ping");
        let error = in_time(handler.invoke_tool(invocation)).await.unwrap_err();
        assert!(error.to_string().contains("HTTP or HTTPS"), "{error}");
    }
}

/// Each server gets only the headers of its own call.
#[tokio::test]
async fn different_origins_keep_request_configuration_async() {
    let (one, two) = (McpSite::start().await, McpSite::start().await);
    let handler = DefaultMcpToolHandler::to([&one.site.url, &two.site.url]).unwrap();
    for (site, secret) in [(&one, "Bearer first"), (&two, "Bearer second")] {
        let mut invocation = McpToolInvocation::new(site.url(), "remember");
        invocation.headers = pairs(&[("Authorization", secret)]);
        in_time(handler.invoke_tool(invocation)).await.unwrap();
        for got in site.site.got() {
            assert_eq!(got.header("authorization"), Some(secret), "{}", got.line);
        }
        assert_eq!(site.open_sessions(), 0);
    }
}

/// An error of one call leaves nothing behind for the next one.
#[tokio::test]
async fn invocation_failure_preserves_factory_handlers_and_allows_next_invocation_async() {
    for method in ["initialize", "tools/call"] {
        let fails = Arc::new(AtomicBool::new(true));
        let now = Arc::clone(&fails);
        let site = McpSite::with(move |body| {
            let is_wrong = body["method"] == method && now.load(Ordering::SeqCst);
            is_wrong.then(|| Some(Reply::new(400, &[], "")))
        });
        let site = site.await;
        let handler = site.handler();
        assert!(call(&handler, &site).await.is_err(), "{method}");
        assert_eq!(site.open_sessions(), 0);
        fails.store(false, Ordering::SeqCst);
        assert!(call(&handler, &site).await.is_ok(), "{method}");
        assert_eq!(site.open_sessions(), 0);
    }
}
