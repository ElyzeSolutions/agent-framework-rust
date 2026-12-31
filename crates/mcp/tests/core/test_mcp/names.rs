//! Names of tools and what the settings say about them.

use agent_framework_core::Values;
use agent_framework_core::types::ErrorKind;
use agent_framework_mcp::{
    ApprovalLists, ApprovalRule, McpServer, McpServerBuilder, OnDemand, ServerCommand,
    normalize_name, prefixed_name,
};
use serde_json::json;

use super::{failure, reload, remote, tools};
use crate::support::fake::{FakeServer, prompt, tool, tool_with};
use crate::support::names;

#[test]
fn test_normalize_mcp_name() {
    assert_eq!(normalize_name("valid_name"), "valid_name");
    assert_eq!(normalize_name("name-with-dashes"), "name-with-dashes");
    assert_eq!(normalize_name("name.with.dots"), "name.with.dots");
    assert_eq!(normalize_name("name with spaces"), "name-with-spaces");
    assert_eq!(
        normalize_name("name@with#special$chars"),
        "name-with-special-chars"
    );
    assert_eq!(normalize_name("name/with\\slashes"), "name-with-slashes");
}

#[test]
fn test_build_prefixed_mcp_name_ignores_empty_normalized_prefix() {
    assert_eq!(prefixed_name("search", Some("---")), "search");
}

#[tokio::test]
async fn test_mcp_transport_subclasses_accept_tool_name_prefix() {
    let command = ServerCommand::new("server");
    assert!(
        McpServer::stdio("stdio", command)
            .tool_name_prefix("stdio")
            .build()
            .is_ok()
    );
    let http = McpServer::http("http", "https://example.com/mcp");
    assert!(http.tool_name_prefix("http").build().is_ok());
    let fake = FakeServer::new().with_tools([tool("search")]);
    let server = fake.builder().tool_name_prefix("fake").build().unwrap();
    assert_eq!(names(&tools(&server).await), ["fake_search"]);
}

/// Counts how many tools a server can have.
async fn limit_of(change: impl Fn(McpServerBuilder) -> McpServerBuilder, items: usize) -> bool {
    let fake = FakeServer::new().with_tools((0..items).map(|n| tool(&format!("tool_{n}"))));
    let server = change(fake.builder()).build().unwrap();
    server.connect(&Values::new()).await.is_ok()
}

/// Says whether a list with this many pages loads.
async fn page_limit_of(
    change: impl Fn(McpServerBuilder) -> McpServerBuilder,
    pages: usize,
) -> bool {
    let pages = (0..pages)
        .map(|n| vec![tool(&format!("tool_{n}"))])
        .collect();
    let fake = FakeServer::new().with_pages("tools/list", pages);
    let server = change(fake.builder()).build().unwrap();
    server.connect(&Values::new()).await.is_ok()
}

#[tokio::test]
async fn test_mcp_transport_subclasses_default_discovery_page_limit() {
    assert!(page_limit_of(|builder| builder, 100).await);
    assert!(!page_limit_of(|builder| builder, 101).await);
    assert!(limit_of(|builder| builder, 1000).await);
    assert!(!limit_of(|builder| builder, 1001).await);
}

#[tokio::test]
async fn test_mcp_transport_subclasses_forward_discovery_page_limit() {
    assert!(page_limit_of(|builder| builder.max_discovery_pages(101), 101).await);
    assert!(!page_limit_of(|builder| builder.max_discovery_pages(101), 102).await);
    assert!(limit_of(|builder| builder.max_discovery_items(1001), 1001).await);
    assert!(!limit_of(|builder| builder.max_discovery_items(1001), 1002).await);
}

#[track_caller]
fn assert_wrong(builder: McpServerBuilder, text: &str) {
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), text);
}

#[test]
fn test_mcp_tool_rejects_non_positive_discovery_page_limit() {
    let builder = FakeServer::new().builder().max_discovery_pages(0);
    assert_wrong(builder, "max_discovery_pages must be positive or None.");
}

#[test]
fn test_mcp_tool_rejects_non_positive_discovery_item_limit() {
    let builder = FakeServer::new().builder().max_discovery_items(0);
    assert_wrong(builder, "max_discovery_items must be positive or None.");
}

#[tokio::test]
async fn test_load_tools_with_tool_name_prefix_preserves_matching_configuration() {
    for configured in ["search_docs", "docs_search_docs"] {
        let schema = json!({"type": "object", "properties": {"query": {"type": "string"}}});
        let fake = FakeServer::new().with_tools([tool_with("search_docs", schema)]);
        let builder = fake
            .builder()
            .tool_name_prefix("docs")
            .allowed_tools([configured]);
        let builder = builder.approval(ApprovalLists::new().always([configured]));
        let list = tools(&builder.build().unwrap()).await;
        assert_eq!(names(&list), ["docs_search_docs"]);
        assert!(list[0].spec().needs_approval);
    }
}

type Change = fn(McpServerBuilder) -> McpServerBuilder;

/// The settings that name `docs_search`.
const POLICIES: [Change; 3] = [
    |builder| builder.allowed_tools(["docs_search"]),
    |builder| builder.approval(ApprovalLists::new().always(["docs_search"])),
    |builder| {
        let lists = ApprovalLists::new().never(["docs_search"]);
        builder.approval(lists.default_needs_approval(false))
    },
];

const ORDERS: [[&str; 2]; 2] = [["search", "docs_search"], ["docs_search", "search"]];

const AMBIGUOUS: &str = "configuration name 'docs_search' is ambiguous";

#[tokio::test]
async fn test_load_tools_rejects_ambiguous_policy_names() {
    for policy in POLICIES {
        for order in ORDERS {
            for (is_paged, on_demand) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let mut pages = vec![order.map(tool).to_vec()];
                if is_paged {
                    pages = order.map(|name| vec![tool(name)]).to_vec();
                }
                let fake = FakeServer::new().with_pages("tools/list", pages);
                let mut builder = policy(fake.builder().tool_name_prefix("docs"));
                if on_demand {
                    builder = builder.on_demand(OnDemand::new());
                }
                let server = builder.build().unwrap();
                let text = failure(server.connect(&Values::new()).await);
                assert!(text.contains(AMBIGUOUS), "{text}");
                assert!(remote(&server).await.is_empty());
            }
        }
    }
}

#[tokio::test]
async fn test_tool_refresh_accepts_unambiguous_rename() {
    for (index, policy) in POLICIES.into_iter().enumerate() {
        for [first, second] in ORDERS {
            let fake = FakeServer::new().with_tools([tool(first)]);
            let server = policy(fake.builder().tool_name_prefix("docs"))
                .build()
                .unwrap();
            tools(&server).await;
            fake.set_tools([tool(second)]);
            let list = reload(&server).await.unwrap();
            assert_eq!(names(&list), [format!("docs_{second}")]);
            assert_eq!(list[0].spec().needs_approval, index == 1);
            crate::support::run(&list[0], json!({})).await.unwrap();
            assert_eq!(fake.last("tools/call")["name"], second);
        }
    }
}

#[tokio::test]
async fn test_overlapping_names_accept_unambiguous_policy() {
    let lists = || {
        let lists = ApprovalLists::new().always(["search"]);
        let lists = lists.never(["search", "docs_docs_search"]);
        lists.default_needs_approval(false)
    };
    let fake = FakeServer::new().with_tools([tool("search"), tool("docs_search")]);
    let builder = || fake.builder().tool_name_prefix("docs").approval(lists());

    let all = tools(&builder().build().unwrap()).await;
    assert_eq!(names(&all), ["docs_search", "docs_docs_search"]);
    assert!(all[0].spec().needs_approval && !all[1].spec().needs_approval);

    let cases: [(&[&str], &[&str]); 3] = [
        (&[], &[]),
        (&["search"], &["docs_search"]),
        (&["docs_docs_search"], &["docs_docs_search"]),
    ];
    for (allowed, expected) in cases {
        let server = builder()
            .allowed_tools(allowed.iter().copied())
            .build()
            .unwrap();
        assert_eq!(names(&tools(&server).await), expected);
    }

    let server = builder().allowed_tools(["docs_search"]).build().unwrap();
    let text = failure(server.connect(&Values::new()).await);
    assert!(text.contains(AMBIGUOUS), "{text}");
}

#[tokio::test]
async fn test_prompts_reject_ambiguous_policy_names() {
    let builder = |fake: &FakeServer| {
        let builder = fake.builder().tool_name_prefix("docs");
        builder.allowed_tools(["docs_search"])
    };
    let pages = ["search", "docs_search"].map(|name| vec![prompt(name)]);
    let fake = FakeServer::new().with_pages("prompts/list", pages.to_vec());
    let server = builder(&fake).build().unwrap();
    let text = failure(server.connect(&Values::new()).await);
    assert!(text.contains(AMBIGUOUS), "{text}");
    assert!(remote(&server).await.is_empty());

    // One name is a tool and the other one a prompt. The list that came first stays.
    for tools_first in [true, false] {
        let fake = FakeServer::new();
        let server = builder(&fake).build().unwrap();
        let (with_tool, with_prompt) = ([tool("search")], [prompt("docs_search")]);
        if tools_first {
            fake.set_tools(with_tool.clone());
        } else {
            fake.set_prompts(with_prompt.clone());
        }
        tools(&server).await;
        let before = remote(&server).await;
        assert_eq!(before.len(), 1);
        fake.set_tools(with_tool);
        fake.set_prompts(with_prompt);
        let text = failure(reload(&server).await);
        assert!(text.contains(AMBIGUOUS), "{text}");
        assert_eq!(remote(&server).await, before);
    }
}

#[tokio::test]
async fn test_allowed_tools_does_not_authorize_normalized_remote_name_collision() {
    let fake = FakeServer::new().with_tools([tool("delete/file")]);
    let server = fake
        .builder()
        .allowed_tools(["delete-file"])
        .build()
        .unwrap();
    assert!(tools(&server).await.is_empty());
    assert_eq!(remote(&server).await[0].local_name(), "delete-file");
}

#[tokio::test]
async fn test_load_tools_rejects_colliding_normalized_tool_names() {
    let fake = FakeServer::new().with_tools([tool("delete/file"), tool("delete-file")]);
    let server = fake
        .builder()
        .allowed_tools(["delete-file"])
        .build()
        .unwrap();
    let text = failure(server.connect(&Values::new()).await);
    let expected = "MCP server advertised multiple tools that map to the same local function name: \
                    'delete/file' and 'delete-file' both map to 'delete-file'.";
    assert_eq!(text, expected);
}

#[tokio::test]
async fn test_allowed_tools_exact_raw_name_allows_normalized_function_name() {
    let fake = FakeServer::new().with_tools([tool("delete/file")]);
    let server = fake
        .builder()
        .allowed_tools(["delete/file"])
        .build()
        .unwrap();
    let list = tools(&server).await;
    assert_eq!(names(&list), ["delete-file"]);
    assert_eq!(
        list[0].spec().additional_properties["_mcp_remote_name"],
        "delete/file"
    );
}

#[tokio::test]
async fn test_approval_mode_does_not_match_normalized_colliding_name() {
    let fake = FakeServer::new().with_tools([tool("delete/file")]);
    let approval = ApprovalRule::from(ApprovalLists::new().always(["delete-file"]));
    let list = tools(&fake.builder().approval(approval).build().unwrap()).await;
    assert_eq!(names(&list), ["delete-file"]);
    assert!(!list[0].spec().needs_approval);
}
