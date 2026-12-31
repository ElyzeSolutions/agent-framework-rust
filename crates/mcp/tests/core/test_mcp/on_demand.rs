//! The model loads the tools that it needs.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{BoxFuture, LiveTools, Session, Tool, ToolContext, Values};
use agent_framework_mcp::{
    ApprovalLists, CallHeaders, Credentials, McpServer, McpServerBuilder, OnDemand, ServerCommand,
};
use http::HeaderMap;
use serde_json::{Value, json};

use crate::support::fake::{FakeServer, tool, tool_with};
use crate::support::{find, names, run_with, text};

const LOADERS: [&str; 3] = ["list_mcp_tools", "load_tool", "unload_tool"];

/// A run of a session with one server.
struct Run {
    server: McpServer,
    session: Session,
    live: LiveTools,
    start: Vec<Tool>,
    values: Values,
}

impl Run {
    async fn new(builder: McpServerBuilder) -> Self {
        Self::with_values(builder, Values::new()).await
    }

    async fn with_values(builder: McpServerBuilder, values: Values) -> Self {
        let server = builder.build().unwrap();
        let session = Session::new();
        let start = server.tools(&values, Some(&session)).await.unwrap();
        let live = LiveTools::new(start.clone());
        Self {
            server,
            session,
            live,
            start,
            values,
        }
    }

    async fn call(&self, tool: &Tool, arguments: Value) -> String {
        let context = ToolContext {
            session: Some(self.session.clone()),
            tools: self.live.clone(),
            values: self.values.clone(),
            ..ToolContext::default()
        };
        text(&run_with(tool, arguments, context).await.unwrap())
    }

    async fn list(&self) -> Vec<Value> {
        let text = self.call(&self.start[0], json!({})).await;
        serde_json::from_str(&text).unwrap()
    }

    async fn load(&self, tool: Value) -> String {
        self.call(&self.start[1], json!({"tool": tool})).await
    }

    async fn unload(&self, tool: Value) -> String {
        self.call(&self.start[2], json!({"tool": tool})).await
    }

    /// The names after the three tools that are always there: now in the run, and at the start of the next run.
    async fn loaded(&self) -> (Vec<String>, Vec<String>) {
        let next = self
            .server
            .tools(&self.values, Some(&self.session))
            .await
            .unwrap();
        let after = |tools: &[Tool]| {
            assert_eq!(names(tools)[..3], names(&self.start)[..3]);
            tools[3..]
                .iter()
                .map(|tool| tool.name().to_owned())
                .collect()
        };
        (after(&self.live.snapshot()), after(&next))
    }

    async fn assert_loaded(&self, expected: &[&str]) {
        let (now, next) = self.loaded().await;
        assert_eq!(now, expected);
        assert_eq!(next, expected);
    }
}

fn three_tools() -> FakeServer {
    let with = |name: &str, description: &str, argument: &str, kind: &str| {
        let schema = json!({"type": "object", "properties": {argument: {"type": kind}}});
        let mut tool = tool_with(name, schema);
        tool["description"] = description.into();
        tool
    };
    FakeServer::new().with_tools([
        with("tool_one", "First tool", "param", "string"),
        with("tool_two", "Second tool", "value", "integer"),
        with("secret_tool", "Secret tool", "secret", "string"),
    ])
}

fn always(names: &[&str]) -> OnDemand {
    OnDemand::new().always_load(names.iter().copied())
}

async fn start(settings: OnDemand) -> Run {
    Run::new(three_tools().builder().on_demand(settings)).await
}

#[test]
fn test_mcp_transport_subclasses_accept_progressive_disclosure_options() {
    let http = McpServer::http("http", "https://example.com/mcp");
    let stdio = McpServer::stdio("stdio", ServerCommand::new("python"));
    for builder in [http, stdio] {
        assert!(builder.on_demand(always(&["search"])).build().is_ok());
    }
}

#[test]
fn test_mcp_transport_subclasses_forward_host_payload_limit() {
    let http = McpServer::http("http", "https://example.com/mcp");
    let stdio = McpServer::stdio("stdio", ServerCommand::new("python"));
    for builder in [http, stdio] {
        assert!(builder.max_host_payload_bytes(101).build().is_ok());
    }
}

#[test]
fn test_mcp_progressive_disclosure_requires_loading_tools() {
    let builder = FakeServer::new().builder().load_tools(false);
    let error = builder.on_demand(OnDemand::new()).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("requires load_tools=True"));
}

#[tokio::test]
async fn test_mcp_progressive_disclosure_exposes_loaders_and_always_loaded_tools() {
    let run = start(always(&["tool_one", "missing_tool"])).await;
    assert_eq!(names(&run.start)[..3], LOADERS);
    assert_eq!(names(&run.start)[3..], ["tool_one"]);
}

#[tokio::test]
async fn test_mcp_progressive_disclosure_filters_always_loaded_loader_name_collisions() {
    let fake = FakeServer::new().with_tools([tool("list_mcp_tools"), tool("tool_one")]);
    let settings = always(&["list_mcp_tools", "tool_one"]);
    let run = Run::new(fake.builder().on_demand(settings)).await;
    assert_eq!(names(&run.start)[..3], LOADERS);
    assert_eq!(names(&run.start)[3..], ["tool_one"]);
}

#[tokio::test]
async fn test_mcp_progressive_disclosure_loader_names_honor_tool_name_prefix() {
    let builder = three_tools().builder().tool_name_prefix("github");
    let run = Run::new(builder.on_demand(always(&["tool_one"]))).await;
    let expected = [
        "github_list_mcp_tools",
        "github_load_tool",
        "github_unload_tool",
        "github_tool_one",
    ];
    assert_eq!(names(&run.start), expected);
    for (tool, verb) in run.start[1..3].iter().zip(["load", "unload"]) {
        let expected = json!({
            "oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
            "description": format!("The MCP tool name, or MCP tool names, to {verb}."),
        });
        assert_eq!(tool.spec().parameters["properties"]["tool"], expected);
    }
}

#[tokio::test]
async fn test_mcp_progressive_list_mcp_tools_only_reports_allowed_tools() {
    let builder = three_tools().builder().allowed_tools(["tool_one"]);
    let list = Run::new(builder.on_demand(OnDemand::new()))
        .await
        .list()
        .await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "tool_one");
    assert_eq!(list[0]["remote_name"], "tool_one");
    assert_eq!(list[0]["description"], "First tool");
    assert_eq!(
        list[0]["parameters"]["properties"],
        json!({"param": {"type": "string"}})
    );
    assert_eq!(list[0]["loaded"], false);
    assert_eq!(list[0]["always_loaded"], false);
}

#[tokio::test]
async fn test_mcp_progressive_list_mcp_tools_skips_loader_name_collisions() {
    let fake = FakeServer::new().with_tools([tool("list_mcp_tools"), tool("tool_one")]);
    let list = Run::new(fake.builder().on_demand(OnDemand::new()))
        .await
        .list()
        .await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "tool_one");
}

#[tokio::test]
async fn test_mcp_progressive_list_mcp_tools_treats_empty_allowed_tools_as_no_tools() {
    let builder = three_tools().builder().allowed_tools([] as [&str; 0]);
    let run = Run::new(builder.on_demand(always(&["tool_one"]))).await;
    assert!(run.list().await.is_empty());
    assert_eq!(names(&run.start), LOADERS);
}

#[tokio::test]
async fn test_mcp_progressive_load_tool_adds_hidden_tool_to_live_tools() {
    let run = start(OnDemand::new()).await;
    let text = run.load(json!("tool_two")).await;
    assert_eq!(
        text,
        "Loaded MCP tool 'tool_two'. It is available on the next model iteration."
    );
    run.assert_loaded(&["tool_two"]).await;
    let list = run.list().await;
    let two = list.iter().find(|item| item["name"] == "tool_two").unwrap();
    assert_eq!(two["loaded"], true);
    assert_eq!(
        run.load(json!("tool_two")).await,
        "MCP tool 'tool_two' is already available."
    );
    run.assert_loaded(&["tool_two"]).await;
}

#[tokio::test]
async fn test_mcp_progressive_load_tool_adds_multiple_hidden_tools_to_live_tools() {
    let run = start(OnDemand::new()).await;
    let expected = "Loaded MCP tool 'tool_one'. It is available on the next model iteration.\n\
                    Loaded MCP tool 'tool_two'. It is available on the next model iteration.";
    assert_eq!(run.load(json!(["tool_one", "tool_two"])).await, expected);
    run.assert_loaded(&["tool_one", "tool_two"]).await;
}

#[tokio::test]
async fn test_mcp_progressive_load_tool_reports_mixed_batch_results() {
    let run = start(always(&["tool_one"])).await;
    let expected = "MCP tool 'tool_one' is already available.\n\
                    Loaded MCP tool 'tool_two'. It is available on the next model iteration.\n\
                    MCP tool 'missing_tool' is not available. Available tools: tool_one, tool_two, secret_tool.";
    let text = run
        .load(json!(["tool_one", "tool_two", "missing_tool"]))
        .await;
    assert_eq!(text, expected);
    run.assert_loaded(&["tool_one", "tool_two"]).await;
}

#[tokio::test]
async fn test_mcp_progressive_unload_tool_removes_dynamically_loaded_tool() {
    let run = start(OnDemand::new()).await;
    run.load(json!("tool_two")).await;
    let text = run.unload(json!("tool_two")).await;
    let expected = "Unloaded MCP tool 'tool_two'. It will be removed on the next model iteration.";
    assert_eq!(text, expected);
    run.assert_loaded(&[]).await;
}

#[tokio::test]
async fn test_mcp_progressive_unload_tool_removes_multiple_dynamically_loaded_tools() {
    let run = start(OnDemand::new()).await;
    run.load(json!(["tool_one", "tool_two"])).await;
    let expected = "Unloaded MCP tool 'tool_one'. It will be removed on the next model iteration.\n\
                    Unloaded MCP tool 'tool_two'. It will be removed on the next model iteration.";
    assert_eq!(run.unload(json!(["tool_one", "tool_two"])).await, expected);
    run.assert_loaded(&[]).await;
}

#[tokio::test]
async fn test_mcp_progressive_unload_tool_rejects_always_loaded_tool() {
    let run = start(always(&["tool_one"])).await;
    let expected = "MCP tool 'tool_one' is configured in always_load and cannot be unloaded.";
    assert_eq!(run.unload(json!("tool_one")).await, expected);
    run.assert_loaded(&["tool_one"]).await;
}

#[tokio::test]
async fn test_mcp_progressive_unload_tool_reports_tool_not_loaded() {
    let run = start(OnDemand::new()).await;
    assert_eq!(
        run.unload(json!("tool_two")).await,
        "MCP tool 'tool_two' is not currently loaded."
    );
}

#[tokio::test]
async fn test_mcp_progressive_unload_tool_reports_mixed_batch_results() {
    let run = start(always(&["tool_one"])).await;
    run.load(json!("tool_two")).await;
    let expected = "MCP tool 'tool_one' is configured in always_load and cannot be unloaded.\n\
                    Unloaded MCP tool 'tool_two'. It will be removed on the next model iteration.\n\
                    MCP tool 'secret_tool' is not currently loaded.\n\
                    MCP tool 'missing_tool' is not available. Available tools: tool_one, tool_two, secret_tool.";
    let names = json!(["tool_one", "tool_two", "secret_tool", "missing_tool"]);
    assert_eq!(run.unload(names).await, expected);
    run.assert_loaded(&["tool_one"]).await;
}

#[tokio::test]
async fn test_mcp_progressive_load_tool_rejects_filtered_tool() {
    let builder = three_tools().builder().allowed_tools(["tool_one"]);
    let run = Run::new(builder.on_demand(OnDemand::new())).await;
    let expected = "MCP tool 'tool_two' is not available. Available tools: tool_one.";
    assert_eq!(run.load(json!("tool_two")).await, expected);
}

#[tokio::test]
async fn test_mcp_progressive_load_tool_rejects_loader_name_collision() {
    let fake = FakeServer::new().with_tools([tool("load_tool")]);
    let run = Run::new(fake.builder().on_demand(OnDemand::new())).await;
    let text = run.load(json!("load_tool")).await;
    assert!(text.contains("Set tool_name_prefix"), "{text}");
}

#[tokio::test]
async fn test_mcp_progressive_resolve_rejects_ambiguous_tool_name() {
    // `docs_search` is the local name of the first tool and the remote name of the second one.
    let fake = FakeServer::new().with_tools([tool("search"), tool("docs_search")]);
    let builder = fake
        .builder()
        .tool_name_prefix("docs")
        .on_demand(OnDemand::new());
    let run = Run::new(builder).await;
    let text = run.load(json!("docs_search")).await;
    assert_eq!(text, "MCP tool name 'docs_search' is ambiguous.");
}

#[tokio::test]
async fn test_mcp_progressive_loaded_tool_preserves_remote_approval_mode() {
    let lists = ApprovalLists::new;
    let cases = [
        (lists().always(["tool_two"]), true),
        (
            lists().default_needs_approval(true).never(["tool_one"]),
            true,
        ),
        (
            lists().default_needs_approval(false).always(["tool_one"]),
            false,
        ),
    ];
    for (approval, expected) in cases {
        let builder = three_tools().builder().approval(approval);
        let run = Run::new(builder.on_demand(OnDemand::new())).await;
        run.load(json!("tool_two")).await;
        let live = run.live.snapshot();
        assert_eq!(find(&live, "tool_two").spec().needs_approval, expected);
    }
}

/// Takes the token from the values of the run.
struct FromValues;

impl Credentials for FromValues {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        let mut headers = HeaderMap::new();
        let token = values.json("some_token").and_then(Value::as_str);
        headers.insert("x-some-token", token.unwrap_or_default().parse().unwrap());
        Box::pin(async { Ok(CallHeaders::new(headers)) })
    }
}

#[tokio::test]
async fn test_mcp_progressive_loaded_http_tool_preserves_runtime_kwargs_for_headers() {
    let schema = json!({
        "type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"],
    });
    let fake = FakeServer::new().with_tools([tool_with("greet", schema)]);
    let builder = fake.builder().credentials(Arc::new(FromValues));
    let values = Values::new().with_json("some_token", "my-secret");
    let run = Run::with_values(builder.on_demand(OnDemand::new()), values).await;
    run.load(json!("greet")).await;
    let live = run.live.snapshot();
    assert_eq!(
        run.call(find(&live, "greet"), json!({"name": "Alice"}))
            .await,
        "ok"
    );

    let call = fake.seen("tools/call").remove(0);
    assert_eq!(call.headers["x-some-token"], "my-secret");
    assert_eq!(call.params["arguments"], json!({"name": "Alice"}));
    let state: BTreeMap<String, Value> = run.session.state().unwrap().into_iter().collect();
    assert!(!format!("{state:?}").contains("my-secret"));
}
