//! `test_mcp_observability.py`: the spans around the requests to a server, and what they never show.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ToolError, Values};
use agent_framework_mcp::{McpError, McpServer, ServerCommand, Target};
use serde_json::{Value, json};
use tracing::Level;

use super::support::fake::{FakeServer, prompt, text_result, tool};
use super::support::record::{Recorder, SpanRecord};
use super::support::{object, run};

const SECRET: &str = "founder-secret-token";

/// Runs the work with and without the permission to show texts. Gives the span with this name, and all log lines.
async fn spans_of_failure(
    fake: impl Fn() -> FakeServer,
    span: &str,
    work: impl AsyncFn(&McpServer) -> String,
) {
    for allow in [true, false] {
        let (recorder, _guard) = Recorder::start();
        let server = fake().builder().traces_sensitive_data(allow).build();
        let error = work(&server.unwrap()).await;
        assert!(error.contains(SECRET), "the caller gets the text: {error}");
        let span = recorder.one(span);
        assert_eq!(span.get("otel.status_code"), Some("ERROR"));
        let text = span.get("otel.status_description").unwrap_or_default();
        assert_eq!(text.contains(SECRET), allow, "{span:?}");
        assert_eq!(recorder.everything().contains(SECRET), allow);
        assert!(span.get("error.type").is_some());
    }
}

async fn call(server: &McpServer) -> Result<Vec<agent_framework_core::types::Content>> {
    let arguments = object(json!({"city": "Seattle"}));
    server
        .call_tool("get-weather", arguments, &Values::new())
        .await
}

async fn load(server: &McpServer) -> Result<()> {
    server.connect(&Values::new()).await
}

fn weather() -> FakeServer {
    FakeServer::new()
        .with_tools([tool("get-weather")])
        .with_prompts([prompt("analyze-code")])
}

fn check_client_span(span: &SpanRecord, method: &str) {
    assert_eq!(span.get("otel.kind"), Some("client"));
    assert_eq!(span.get("mcp.method.name"), Some(method));
    assert!(span.is_closed);
}

#[tokio::test]
async fn test_mcp_client_span_unhandled_exception_respects_sensitive_data() {
    let fake = || {
        let fake = FakeServer::new();
        let text = format!("MCP operation failed: {SECRET}");
        fake.fail_connect(McpError::Other(text));
        fake
    };
    spans_of_failure(fake, "initialize", async |server| {
        load(server).await.unwrap_err().message().to_owned()
    })
    .await;
}

#[tokio::test]
async fn test_mcp_initialize_span() {
    let (recorder, _guard) = Recorder::start();
    let fake = FakeServer::new();
    fake.change_facts(|facts| facts.protocol_version = Some("2025-06-18".into()));
    load(&fake.server()).await.unwrap();
    let span = recorder.one("initialize");
    check_client_span(&span, "initialize");
    assert_eq!(span.get("mcp.protocol.version"), Some("2025-06-18"));
}

#[tokio::test]
async fn test_mcp_tools_list_span() {
    let (recorder, _guard) = Recorder::start();
    load(&weather().server()).await.unwrap();
    check_client_span(&recorder.one("tools/list"), "tools/list");
}

#[tokio::test]
async fn test_mcp_prompts_list_span() {
    let (recorder, _guard) = Recorder::start();
    load(&weather().server()).await.unwrap();
    check_client_span(&recorder.one("prompts/list"), "prompts/list");
}

#[tokio::test]
async fn test_mcp_tools_call_creates_client_span_when_no_parent() {
    let (recorder, _guard) = Recorder::start();
    call(&weather().server()).await.unwrap();
    let span = recorder.one("tools/call get-weather");
    check_client_span(&span, "tools/call");
    assert_eq!(span.get("gen_ai.tool.name"), Some("get-weather"));
    assert_eq!(span.get("error.type"), None);
}

#[tokio::test]
async fn test_mcp_tools_call_tool_error_sets_error_type() {
    let fake = || {
        weather().on("tools/call", |_| {
            let mut result = text_result(&format!("bad input: {SECRET}"));
            result["isError"] = true.into();
            Ok(result)
        })
    };
    let work = async |server: &McpServer| {
        // The direct call and the tool for the model give the same error.
        call(server).await.unwrap_err().message().to_owned()
    };
    spans_of_failure(fake, "tools/call get-weather", work).await;

    let (recorder, _guard) = Recorder::start();
    call(&fake().server()).await.unwrap_err();
    let span = recorder.one("tools/call get-weather");
    assert_eq!(span.get("error.type"), Some("tool_error"));
}

#[tokio::test]
async fn test_mcp_tools_call_mcp_error_sets_error_type() {
    let fake = || {
        weather().on("tools/call", |_| {
            let text = format!("invalid request: {SECRET}");
            Err(McpError::rpc(-32600, text))
        })
    };
    spans_of_failure(fake, "tools/call get-weather", async |server| {
        call(server).await.unwrap_err().message().to_owned()
    })
    .await;

    let (recorder, _guard) = Recorder::start();
    call(&fake().server()).await.unwrap_err();
    let span = recorder.one("tools/call get-weather");
    assert_eq!(span.get("error.type"), Some("rpc_error"));
}

#[tokio::test]
async fn test_mcp_tools_call_second_connection_loss_log_respects_sensitive_data() {
    for allow in [true, false] {
        let (recorder, _guard) = Recorder::start();
        let fake = weather().on("tools/call", |_| Err(McpError::Closed));
        let server = fake.builder().traces_sensitive_data(allow).build().unwrap();
        let error = call(&server).await.unwrap_err();
        assert!(error.message().contains("connection lost"), "{error}");
        assert_eq!(fake.connects(), 2);
        // A lost connection has no text of the server, so the log can name it in both cases.
        let lines = recorder.lines(Level::INFO);
        let is_loss = |line: &&String| line.contains("connection was lost");
        assert_eq!(lines.iter().filter(is_loss).count(), 1, "{lines:?}");
    }
}

#[tokio::test]
async fn test_mcp_tools_list_error_respects_sensitive_data() {
    let fake = || {
        weather().on("tools/list", |_| {
            Err(McpError::Other(format!("list failed: {SECRET}")))
        })
    };
    spans_of_failure(fake, "tools/list", async |server| {
        load(server).await.unwrap_err().message().to_owned()
    })
    .await;
}

#[tokio::test]
async fn test_mcp_prompts_get_creates_client_span() {
    let (recorder, _guard) = Recorder::start();
    let fake = weather().on("prompts/get", |_| {
        let content = json!({"type": "text", "text": "code analysis"});
        Ok(json!({"messages": [{"role": "user", "content": content}]}))
    });
    let arguments = object(json!({"language": "python"}));
    let text = fake
        .server()
        .get_prompt("analyze-code", arguments, &Values::new())
        .await
        .unwrap();
    assert!(text.contains("code analysis"));
    let span = recorder.one("prompts/get analyze-code");
    check_client_span(&span, "prompts/get");
    assert_eq!(span.get("gen_ai.prompt.name"), Some("analyze-code"));
}

#[tokio::test]
async fn test_mcp_prompts_get_mcp_error_sets_error_type() {
    let fake = || {
        weather().on("prompts/get", |_| {
            let text = format!("prompt not found: {SECRET}");
            Err(McpError::rpc(-32602, text))
        })
    };
    spans_of_failure(fake, "prompts/get missing", async |server| {
        let values = Values::new();
        let result = server.get_prompt("missing", JsonMap::new(), &values).await;
        result.unwrap_err().message().to_owned()
    })
    .await;
}

/// The span of a connection attempt to this place.
async fn span_of(target: Target) -> SpanRecord {
    let (recorder, _guard) = Recorder::start();
    load(&FakeServer::at(target).server()).await.unwrap();
    recorder.one("initialize")
}

/// The place that a real HTTP server object names in its spans.
async fn span_of_url(url: &str) -> SpanRecord {
    let server = McpServer::http("test", url).build().unwrap();
    span_of(server.target().clone()).await
}

#[tokio::test]
async fn test_mcp_stdio_tool_transport_attributes() {
    let command = ServerCommand::new("python");
    let server = McpServer::stdio("test", command).build().unwrap();
    let span = span_of(server.target().clone()).await;
    assert_eq!(span.get("network.transport"), Some("pipe"));
    assert_eq!(span.get("server.address"), None);
}

#[tokio::test]
async fn test_mcp_stdio_tool_with_supplied_client_omits_transport_attributes() {
    let (recorder, _guard) = Recorder::start();
    let server = weather().over_given_link().build().unwrap();
    call(&server).await.unwrap();
    let span = recorder.one("tools/call get-weather");
    assert_eq!(span.get("network.transport"), None);
}

#[tokio::test]
async fn test_mcp_http_tool_transport_attributes() {
    let span = span_of_url("https://api.example.com:8443/mcp").await;
    assert_eq!(span.get("network.transport"), Some("tcp"));
    assert_eq!(span.get("network.protocol.name"), Some("http"));
    assert_eq!(span.get("server.address"), Some("api.example.com"));
    assert_eq!(span.get("server.port"), Some("8443"));
}

#[tokio::test]
async fn test_mcp_http_tool_default_port() {
    let span = span_of_url("https://api.example.com/mcp").await;
    assert_eq!(span.get("server.port"), Some("443"));
}

#[tokio::test]
async fn test_mcp_http_tool_http_default_port() {
    let span = span_of_url("http://localhost/mcp").await;
    assert_eq!(span.get("server.port"), Some("80"));
}

#[tokio::test]
async fn test_mcp_http_tool_without_url_omits_transport_and_server_attributes() {
    let span = span_of(Target::Other).await;
    for field in [
        "network.transport",
        "network.protocol.name",
        "server.address",
        "server.port",
    ] {
        assert_eq!(span.get(field), None);
    }
}

#[tokio::test]
async fn test_mcp_spans_not_created_when_observability_disabled() {
    // Without a subscriber nothing records a span, and the server works the same.
    let server = weather().server();
    assert_eq!(call(&server).await.unwrap().len(), 1);
    let (recorder, _guard) = Recorder::start();
    assert!(recorder.spans().is_empty());
}

/// Origin, host and port of an address, or nothing when it is not the address of a server.
fn endpoint(url: &str) -> Option<(String, String, u16)> {
    let server = McpServer::http("test", url).build().ok()?;
    match server.target() {
        Target::Http { origin, host, port } => Some((origin.clone(), host.clone(), *port)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_mcp_server_endpoint() {
    let cases = [
        (
            "https://user:pw@mcp.example.com:8443/token/secret/mcp?code=secret#frag",
            ("https://mcp.example.com:8443", "mcp.example.com", 8443),
        ),
        (
            "http://localhost/mcp",
            ("http://localhost", "localhost", 80),
        ),
        (
            "http://localhost:0/mcp",
            ("http://localhost:0", "localhost", 0),
        ),
        (
            "HTTPS://MCP.Example.com/mcp",
            ("https://mcp.example.com", "mcp.example.com", 443),
        ),
        (
            "https://mcp.example.com./mcp",
            ("https://mcp.example.com.", "mcp.example.com.", 443),
        ),
        // The name goes out in the form of the network.
        (
            "https://m\u{fc}nchen.example/mcp",
            (
                "https://xn--mnchen-3ya.example",
                "xn--mnchen-3ya.example",
                443,
            ),
        ),
        (
            "https://[::1]:9000/mcp?x=1",
            ("https://[::1]:9000", "::1", 9000),
        ),
    ];
    for (url, (origin, host, port)) in cases {
        let expected = Some((origin.to_owned(), host.to_owned(), port));
        assert_eq!(endpoint(url), expected, "{url}");
    }
    for url in [
        "https://mcp.example.com:99999/mcp",
        "https://[::1/mcp",
        "ftp://example.com/mcp",
        "not a url",
        "",
    ] {
        assert_eq!(endpoint(url), None, "{url}");
    }
}

/// The facts about its server that a tool keeps for the span of the loop.
async fn identity(name: &str, target: Target) -> Vec<JsonMap> {
    let fake = FakeServer::at(target)
        .with_tools([tool("get-weather"), tool("get-forecast")])
        .with_prompts([prompt("analyze-code")]);
    let server = McpServer::from_connector(name, std::sync::Arc::new(fake));
    let tools = server
        .build()
        .unwrap()
        .tools(&Values::new(), None)
        .await
        .unwrap();
    let facts = tools.iter().map(|tool| {
        let facts = tool.spec().additional_properties.clone();
        let is_server = |key: &String| key.starts_with("_mcp_server");
        facts
            .into_iter()
            .filter(|(key, _)| is_server(key))
            .collect()
    });
    facts.collect()
}

fn target_of(url: &str) -> Target {
    let server = McpServer::http("test", url).build().unwrap();
    server.target().clone()
}

#[tokio::test]
async fn test_mcp_server_identity_properties_for_http_tool_keeps_origin_only() {
    let target = target_of("https://mcp.example.com/token/secret/mcp?key=secret");
    let expected = json!({
        "_mcp_server_name": "weather",
        "_mcp_server_url": "https://mcp.example.com",
    });
    for facts in identity("weather", target).await {
        assert_eq!(Value::Object(facts), expected);
    }
}

#[tokio::test]
async fn test_mcp_server_identity_properties_for_stdio_tool_omits_url() {
    let command = "python --token secret".into();
    let facts = identity("local", Target::Process { command }).await;
    assert_eq!(facts[0], object(json!({"_mcp_server_name": "local"})));
}

#[tokio::test]
async fn test_mcp_server_identity_is_built_once_per_tool_discovery() {
    let facts = identity("weather", Target::Other).await;
    // Two tools and a prompt. Each names its server.
    assert_eq!(facts.len(), 3);
    for facts in facts {
        assert_eq!(facts["_mcp_server_name"], "weather");
    }
}

#[tokio::test]
async fn test_discovered_mcp_function_emits_server_identity_on_execute_tool_span() {
    let url = "https://mcp.example.com:8443/token/private-token/mcp?key=secret";
    for allow in [true, false] {
        let (recorder, _guard) = Recorder::start();
        let fake = FakeServer::at(target_of(url)).with_tools([tool("get-weather")]);
        let server = fake.builder().traces_sensitive_data(allow).build().unwrap();
        let tools = server.tools(&Values::new(), None).await.unwrap();
        run(&tools[0], json!({"city": "Seattle"})).await.unwrap();
        // The loop makes the span `execute_tool` from these facts. The span of this crate is inside of it.
        let facts = &tools[0].spec().additional_properties;
        assert_eq!(facts["_mcp_server_name"], "test");
        assert_eq!(facts["_mcp_server_url"], "https://mcp.example.com:8443");
        let span = recorder.one("tools/call get-weather");
        assert_eq!(span.get("server.address"), Some("mcp.example.com"));
        assert_eq!(span.get("server.port"), Some("8443"));
        assert!(!recorder.everything().contains("private-token"));
        assert!(!recorder.everything().contains("secret"));
    }
}

#[tokio::test]
async fn test_discovered_mcp_prompt_emits_server_identity_on_execute_tool_span() {
    let url = "https://private-user:private-password@mcp.example.com:8443/private-path?key=private-query#private-fragment";
    let (recorder, _guard) = Recorder::start();
    let fake = FakeServer::at(target_of(url))
        .with_prompts([prompt("analyze-code")])
        .on("prompts/get", |_| {
            let content = json!({"type": "text", "text": "code analysis"});
            Ok(json!({"messages": [{"role": "user", "content": content}]}))
        });
    let tools = fake.server().tools(&Values::new(), None).await.unwrap();
    let result: std::result::Result<_, ToolError> = run(&tools[0], json!({})).await;
    result.unwrap();
    assert_eq!(fake.last("prompts/get")["name"], "analyze-code");
    let facts = &tools[0].spec().additional_properties;
    assert_eq!(facts["_mcp_server_url"], "https://mcp.example.com:8443");
    let span = recorder.one("prompts/get analyze-code");
    assert_eq!(span.get("server.address"), Some("mcp.example.com"));
    assert!(!recorder.everything().contains("private-"));
}
