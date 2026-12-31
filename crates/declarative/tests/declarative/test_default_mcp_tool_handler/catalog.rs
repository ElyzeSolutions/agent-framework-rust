//! The reserved tool `tools/list`.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_declarative::{DefaultMcpToolHandler, McpToolHandler as _, McpToolInvocation};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use super::in_mode;
use crate::support::mcp::{McpSite, error, result};
use crate::support::site::Reply;

/// A server with these pages of tools. The cursor of a page is its number.
async fn pages(pages: Vec<Vec<Value>>) -> McpSite {
    let pages = Arc::new(pages);
    McpSite::with(move |body| {
        if body["method"] != "tools/list" {
            return None;
        }
        let cursor = body["params"]["cursor"].as_str().unwrap_or("0");
        let number: usize = cursor.parse().unwrap();
        let mut page = json!({"tools": pages[number]});
        if number + 1 < pages.len() {
            page["nextCursor"] = (number + 1).to_string().into();
        }
        Some(Some(result(body, &page)))
    })
    .await
}

fn tool(name: &str) -> Value {
    json!({"name": name, "inputSchema": {"type": "object"}})
}

async fn list(handler: &DefaultMcpToolHandler, site: &McpSite) -> Result<String, Error> {
    let call = McpToolInvocation::new(site.url(), "tools/list");
    let result = in_time(handler.invoke_tool(call)).await?;
    assert_eq!(site.open_sessions(), 0);
    Ok(result.outputs[0].as_text().unwrap().to_owned())
}

/// A limit cannot be negative here. Zero of something is an error, as in Python.
#[tokio::test]
async fn test_invalid_discovery_limit_raises() {
    let site = pages(vec![vec![tool("a")]]).await;
    for handler in [
        site.handler().max_discovery_pages(0),
        site.handler().max_discovery_items(0),
    ] {
        let error = list(&handler, &site).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    }
}

#[tokio::test]
async fn test_list_tools_rejects_arguments_before_provider() {
    let site = McpSite::start().await;
    let (handler, calls) = in_mode(&site, "borrowed");
    let call = McpToolInvocation {
        arguments: JsonMap::from_iter([("unexpected".to_owned(), json!(true))]),
        ..McpToolInvocation::new(site.url(), "tools/list")
    };
    let error = in_time(handler.invoke_tool(call)).await.unwrap_err();
    let text = "The reserved MCP 'tools/list' operation does not accept tool arguments";
    assert!(error.to_string().contains(text), "{error}");
    assert_eq!(calls.load(Ordering::SeqCst) + site.site.got().len(), 0);
}

#[tokio::test]
async fn test_list_tools_preserves_catalog_and_pagination() {
    let first = json!({
        "name": "first",
        "description": "description",
        "inputSchema": {"type": "object"},
        "outputSchema": {"type": "object"},
        "title": "not for the author",
    });
    let site = pages(vec![vec![first], vec![tool("second")]]).await;
    let text = list(&site.handler(), &site).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"tools": [
            {
                "name": "first",
                "description": "description",
                "inputSchema": {"type": "object"},
                "outputSchema": {"type": "object"},
            },
            {
                "name": "second",
                "description": null,
                "inputSchema": {"type": "object"},
                "outputSchema": null,
            },
        ]})
    );
    assert!(text.contains("\n  "), "{text}");
    let cursors: Vec<_> = site.sent("tools/list").into_iter().collect();
    assert_eq!(cursors.len(), 2);
    assert_eq!(cursors[1]["cursor"], "1");
    assert_eq!(site.sent("tools/call").len(), 0);
}

#[tokio::test]
async fn test_list_tools_stops_before_fetching_past_page_limit() {
    let site = pages(vec![vec![], vec![], vec![]]).await;
    let handler = site.handler().max_discovery_pages(2);
    let error = list(&handler, &site).await.unwrap_err().to_string();
    assert!(error.contains("max_discovery_pages=2"), "{error}");
    assert_eq!(site.sent("tools/list").len(), 2);
    assert_eq!(site.open_sessions(), 0);
}

#[tokio::test]
async fn test_list_tools_rejects_catalog_over_item_limit() {
    let site = pages(vec![vec![tool("a")], vec![tool("b"), tool("c")], vec![]]).await;
    let handler = site.handler().max_discovery_items(2);
    let error = list(&handler, &site).await.unwrap_err().to_string();
    assert!(error.contains("max_discovery_items=2"), "{error}");
    assert_eq!(site.sent("tools/list").len(), 2);
    assert_eq!(site.open_sessions(), 0);
}

#[tokio::test]
async fn test_list_tools_accepts_catalog_within_limits() {
    for limit in [Some(2), None] {
        let site = pages(vec![vec![tool("a")], vec![tool("b")]]).await;
        let handler = site.handler();
        let handler = handler
            .max_discovery_pages(limit)
            .max_discovery_items(limit);
        let text = list(&handler, &site).await.unwrap();
        let catalog: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(catalog["tools"][0]["name"], "a");
        assert_eq!(catalog["tools"][1]["name"], "b");
    }
}

/// A server that ends each session before the list comes.
#[tokio::test]
async fn test_list_tools_disconnected_error() {
    let site = McpSite::with(|body| {
        (body["method"] == "tools/list").then(|| Some(Reply::new(404, &[], "expired")))
    })
    .await;
    let error = list(&site.handler(), &site).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ToolExecution, "{error}");
}

#[tokio::test]
async fn test_list_tools_transport_error() {
    let refused = McpSite::with(|body| {
        (body["method"] == "tools/list").then(|| Some(error(body, -32603, "MCP error")))
    });
    let broken = McpSite::with(|body| {
        (body["method"] == "tools/list").then(|| Some(Reply::new(500, &[], "down")))
    });
    for site in [refused.await, broken.await] {
        let error = list(&site.handler(), &site).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ToolExecution, "{error}");
        assert_eq!(site.open_sessions(), 0);
    }
}
