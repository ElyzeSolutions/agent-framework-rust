//! Pages and limits of the lists.

use agent_framework_core::Values;
use agent_framework_core::types::Result;
use agent_framework_mcp::{McpError, McpServer, McpServerBuilder};
use serde_json::{Value, json};

use super::{failure, reload, remote, tools};
use crate::support::fake::{FakeServer, prompt, tool, tool_with};
use crate::support::{find, names};

/// Each list with the function that makes one of its entries.
/// Makes an item with this name.
type Make = fn(&str) -> Value;

const LISTS: [(&str, Make); 2] = [("tools/list", tool), ("prompts/list", prompt)];

/// Loads pages with these names. Then both lists count the same way.
struct Loaded {
    fake: FakeServer,
    server: McpServer,
    result: Result<Vec<String>>,
}

async fn load(
    list: (&'static str, fn(&str) -> Value),
    pages: &[&[&str]],
    change: impl Fn(McpServerBuilder) -> McpServerBuilder,
) -> Loaded {
    let (method, entry) = list;
    let pages = pages
        .iter()
        .map(|page| page.iter().map(|name| entry(name)).collect());
    let fake = FakeServer::new().with_pages(method, pages.collect());
    let server = change(fake.builder()).build().unwrap();
    let result = server.tools(&Values::new(), None).await;
    let result = result.map(|tools| tools.iter().map(|tool| tool.name().to_owned()).collect());
    Loaded {
        fake,
        server,
        result,
    }
}

const TOOLS: (&str, fn(&str) -> Value) = LISTS[0];
const PROMPTS: (&str, fn(&str) -> Value) = LISTS[1];

fn same(builder: McpServerBuilder) -> McpServerBuilder {
    builder
}

async fn assert_pages(list: (&'static str, fn(&str) -> Value)) {
    let loaded = load(list, &[&["one", "two"], &["three"], &["four"]], same).await;
    assert_eq!(loaded.result.unwrap(), ["one", "two", "three", "four"]);
    let cursors = loaded.fake.seen(list.0);
    let cursors: Vec<_> = cursors
        .iter()
        .map(|seen| seen.params.get("cursor"))
        .collect();
    assert_eq!(
        cursors,
        [None, Some(&json!("page-2")), Some(&json!("page-3"))]
    );
}

#[tokio::test]
async fn test_load_tools_with_pagination() {
    assert_pages(TOOLS).await;
}

#[tokio::test]
async fn test_load_prompts_with_pagination() {
    assert_pages(PROMPTS).await;
}

async fn assert_page_limit(list: (&'static str, fn(&str) -> Value)) {
    let pages: &[&[&str]] = &[&["one"], &["two"], &["three"]];
    let loaded = load(list, pages, |builder| builder.max_discovery_pages(2)).await;
    let text = failure(loaded.result);
    assert!(text.contains("max_discovery_pages=2"), "{text}");
    assert_eq!(loaded.fake.count(list.0), 2);
    assert!(remote(&loaded.server).await.is_empty());
}

#[tokio::test]
async fn test_load_tools_rejects_catalog_exceeding_page_limit() {
    assert_page_limit(TOOLS).await;
}

#[tokio::test]
async fn test_load_prompts_rejects_catalog_exceeding_page_limit() {
    assert_page_limit(PROMPTS).await;
}

async fn assert_at_page_limit(list: (&'static str, fn(&str) -> Value)) {
    let loaded = load(list, &[&["one"], &["two"]], |builder| {
        builder.max_discovery_pages(2)
    })
    .await;
    assert_eq!(loaded.result.unwrap(), ["one", "two"]);
    assert_eq!(loaded.fake.count(list.0), 2);
}

#[tokio::test]
async fn test_load_tools_accepts_catalog_completing_at_page_limit() {
    assert_at_page_limit(TOOLS).await;
}

#[tokio::test]
async fn test_load_prompts_accepts_catalog_completing_at_page_limit() {
    assert_at_page_limit(PROMPTS).await;
}

#[tokio::test]
async fn test_load_tools_allows_unbounded_pagination_when_limit_is_none() {
    let pages = [[].as_slice(); 101];
    let loaded = load(TOOLS, &pages, |builder| builder.max_discovery_pages(None)).await;
    assert!(loaded.result.unwrap().is_empty());
    assert_eq!(loaded.fake.count("tools/list"), 101);
    // The usual limit is 100.
    assert!(failure(load(TOOLS, &pages, same).await.result).contains("max_discovery_pages=100"));
}

#[tokio::test]
async fn test_catalog_discovery_accepts_items_at_limit() {
    for list in LISTS {
        let loaded = load(list, &[&["one", "two"]], |builder| {
            builder.max_discovery_items(2)
        })
        .await;
        assert_eq!(loaded.result.unwrap(), ["one", "two"]);
    }
}

#[tokio::test]
async fn test_catalog_discovery_rejects_items_exceeding_limit() {
    let cases: [&[&[&str]]; 2] = [&[&["one", "two", "three"]], &[&["one", "two"], &["three"]]];
    for list in LISTS {
        for pages in cases {
            let loaded = load(list, pages, |builder| builder.max_discovery_items(2)).await;
            let text = failure(loaded.result);
            assert!(text.contains("max_discovery_items=2"), "{text}");
            assert!(remote(&loaded.server).await.is_empty());
        }
    }
}

#[tokio::test]
async fn test_load_tools_adds_properties_to_zero_arg_tool_schema() {
    let normal =
        json!({"type": "object", "properties": {"x": {"type": "string"}}, "required": ["x"]});
    let fake = FakeServer::new().with_tools([
        tool_with("zero_arg_tool", json!({"type": "object"})),
        tool_with("normal_tool", normal.clone()),
        tool_with("string_schema_tool", json!({"type": "string"})),
        tool_with("empty_schema_tool", json!({})),
        tool_with("none_schema_tool", Value::Null),
    ]);
    let server = fake.server();
    let list = tools(&server).await;
    assert_eq!(list.len(), 5);
    let schema = |name: &str| (*find(&list, name).spec().parameters).clone();
    assert_eq!(
        schema("zero_arg_tool"),
        json!({"type": "object", "properties": {}})
    );
    assert_eq!(schema("normal_tool"), normal);
    assert_eq!(schema("string_schema_tool"), json!({"type": "string"}));
    assert_eq!(schema("empty_schema_tool"), json!({}));
    assert_eq!(schema("none_schema_tool"), json!({}));
}

#[tokio::test]
async fn test_catalog_discovery_follows_empty_string_cursor() {
    for (method, entry) in LISTS {
        let key = method.trim_end_matches("/list");
        let fake = FakeServer::new().on(method, move |params| match params.get("cursor") {
            None => Ok(json!({key: [entry("first")], "nextCursor": ""})),
            Some(cursor) => {
                assert_eq!(cursor, "");
                Ok(json!({ key: [entry("second")] }))
            }
        });
        assert_eq!(names(&tools(&fake.server()).await), ["first", "second"]);
        assert_eq!(fake.count(method), 2);
    }
}

#[tokio::test]
async fn test_load_tools_pagination_with_duplicates() {
    let loaded = load(TOOLS, &[&["one", "two"], &["one", "three"]], same).await;
    assert_eq!(loaded.result.unwrap(), ["one", "two", "three"]);
}

#[tokio::test]
async fn test_load_prompts_pagination_with_duplicates() {
    let loaded = load(PROMPTS, &[&["one"], &["one", "two"]], same).await;
    assert_eq!(loaded.result.unwrap(), ["one", "two"]);
}

#[tokio::test]
async fn test_mcp_tool_deduplication() {
    let pages: &[&[&str]] = &[&["analyze_content", "extract_info"]];
    let loaded = load(TOOLS, pages, same).await;
    assert_eq!(loaded.result.unwrap().len(), 2);
    let all = ["analyze_content", "extract_info", "new_function"];
    loaded.fake.set_tools(all.map(tool));
    assert_eq!(names(&reload(&loaded.server).await.unwrap()), all);
}

async fn assert_one_load(list: (&'static str, fn(&str) -> Value)) {
    let loaded = load(list, &[&[]], same).await;
    // An empty list is also a list.
    loaded.server.connect(&Values::new()).await.unwrap();
    assert!(tools(&loaded.server).await.is_empty());
    assert_eq!(loaded.fake.count(list.0), 1);
}

#[tokio::test]
async fn test_load_tools_prevents_multiple_calls() {
    assert_one_load(TOOLS).await;
}

#[tokio::test]
async fn test_load_prompts_prevents_multiple_calls() {
    assert_one_load(PROMPTS).await;
}

#[tokio::test]
async fn test_load_tools_concurrent_reload_does_not_duplicate_tools_and_preserves_meta() {
    let mut definition = tool("tool_1");
    definition["_meta"] = json!({"echo": "tool_1"});
    let fake = FakeServer::new().with_tools([definition]);
    let server = fake.server();
    let (first, second) = tokio::join!(reload(&server), reload(&server));
    assert_eq!(names(&first.unwrap()), ["tool_1"]);
    assert_eq!(names(&second.unwrap()), ["tool_1"]);
    assert_eq!(fake.count("tools/list"), 2);
    server
        .call_tool("tool_1", serde_json::Map::new(), &Values::new())
        .await
        .unwrap();
    assert_eq!(fake.last("tools/call")["_meta"], json!({"echo": "tool_1"}));
}

#[tokio::test]
async fn test_load_prompts_concurrent_reload_does_not_duplicate_prompts() {
    let fake = FakeServer::new().with_prompts([prompt("prompt_1")]);
    let server = fake.server();
    let (first, second) = tokio::join!(reload(&server), reload(&server));
    assert_eq!(names(&first.unwrap()), ["prompt_1"]);
    assert_eq!(names(&second.unwrap()), ["prompt_1"]);
    assert_eq!(fake.count("prompts/list"), 2);
}

async fn assert_failed_load(method: &'static str) {
    let fake = FakeServer::new();
    fake.next(method, Err(McpError::Other("Connection error".into())));
    let server = fake.server();
    let text = failure(server.connect(&Values::new()).await);
    assert!(text.contains("Connection error"), "{text}");
    assert_eq!(fake.count(method), 1);
    // The next use tries again.
    server.connect(&Values::new()).await.unwrap();
}

#[tokio::test]
async fn test_load_tools_pagination_exception_handling() {
    assert_failed_load("tools/list").await;
}

#[tokio::test]
async fn test_load_prompts_pagination_exception_handling() {
    assert_failed_load("prompts/list").await;
}

#[tokio::test]
async fn test_load_tools_empty_pagination() {
    let loaded = load(TOOLS, &[&[]], same).await;
    assert!(loaded.result.unwrap().is_empty());
    assert_eq!(loaded.fake.count("tools/list"), 1);
}

#[tokio::test]
async fn test_load_prompts_empty_pagination() {
    let loaded = load(PROMPTS, &[&[]], same).await;
    assert!(loaded.result.unwrap().is_empty());
    assert_eq!(loaded.fake.count("prompts/list"), 1);
}

#[tokio::test]
async fn test_reconnect_replaces_catalog_cache() {
    let loaded = load(TOOLS, &[&["tool_1"]], same).await;
    assert_eq!(names(&tools(&loaded.server).await), ["tool_1"]);
    assert_eq!(loaded.fake.count("tools/list"), 1);
    loaded.fake.set_tools([tool("tool_2")]);
    loaded.server.close().await;
    assert_eq!(names(&tools(&loaded.server).await), ["tool_2"]);
    assert_eq!(loaded.fake.count("tools/list"), 2);
}
