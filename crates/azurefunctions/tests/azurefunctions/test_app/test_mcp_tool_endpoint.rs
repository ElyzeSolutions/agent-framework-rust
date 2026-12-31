use std::sync::Arc;

use agent_framework_azurefunctions::{AgentOptions, AppSettings, FunctionApp};
use agent_framework_core::Agent;
use serde_json::{Value, json};

use crate::host::{Echo, Host, app_with, functions};

fn settings(mcp_tools: bool) -> AppSettings {
    AppSettings {
        mcp_tools,
        ..AppSettings::default()
    }
}

fn tools(app: &FunctionApp) -> Vec<String> {
    functions(app, "mcpToolTrigger")
}

fn with_tool(app_has: bool, agent_has: bool) -> FunctionApp {
    let mut app = app_with(settings(app_has), []);
    let options = AgentOptions {
        mcp_tool: Some(agent_has),
        ..AgentOptions::default()
    };
    app.add_agent_with(Echo::named("TestAgent"), options)
        .unwrap();
    app
}

/// The binding of the only tool.
fn binding(agent: Arc<dyn Agent>) -> Value {
    let app = app_with(settings(true), [agent]);
    let functions = app.functions().unwrap();
    let tool = functions
        .iter()
        .find(|one| one.trigger() == "mcpToolTrigger");
    tool.unwrap().bindings()[0].clone()
}

fn context(arguments: &Value) -> Value {
    json!({"name": "TestAgent", "arguments": arguments})
}

#[test]
fn test_init_with_mcp_tool_endpoint_enabled() {
    let app = app_with(settings(true), [Echo::named("TestAgent")]);

    assert_eq!(tools(&app), ["mcptool-TestAgent"]);
}

#[test]
fn test_init_with_mcp_tool_endpoint_disabled() {
    assert!(!AppSettings::default().mcp_tools);
    let app = app_with(settings(false), [Echo::named("TestAgent")]);

    assert_eq!(tools(&app), [""; 0]);
}

#[test]
fn test_add_agent_with_mcp_tool_trigger_enabled() {
    assert_eq!(tools(&with_tool(false, true)), ["mcptool-TestAgent"]);
}

#[test]
fn test_add_agent_with_mcp_tool_trigger_disabled() {
    assert_eq!(tools(&with_tool(true, false)), [""; 0]);
}

#[test]
fn test_agent_override_enables_mcp_when_app_disabled() {
    let app = with_tool(false, true);

    assert!(!app.settings().mcp_tools);
    assert_eq!(tools(&app).len(), 1);
}

#[test]
fn test_agent_override_disables_mcp_when_app_enabled() {
    let app = with_tool(true, false);

    assert!(app.settings().mcp_tools);
    assert_eq!(tools(&app), [""; 0]);
}

#[test]
fn test_setup_mcp_tool_trigger_registers_decorators() {
    let binding = binding(Echo::described("MCPToolAgent", "Test MCP Tool"));

    assert_eq!(binding["name"], "context");
    assert_eq!(binding["toolName"], "MCPToolAgent");
    assert_eq!(binding["description"], "Test MCP Tool");
    let properties = binding["toolProperties"].as_str().unwrap();
    let properties: Vec<Value> = serde_json::from_str(properties).unwrap();
    let names: Vec<_> = properties.iter().map(|one| &one["propertyName"]).collect();
    assert_eq!(names, ["query", "sessionId"]);
}

#[test]
fn test_setup_mcp_tool_trigger_uses_default_description() {
    let binding = binding(Echo::named("NoDescAgent"));

    assert_eq!(binding["description"], "Interact with NoDescAgent agent");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_with_json_string() {
    let host = Host::of(Echo::named("TestAgent"));
    let context = r#"{"arguments": {"query": "test query", "sessionId": "test-session"}}"#;

    let answer = host
        .app
        .call_tool("TestAgent", &host.client(), context)
        .await;

    assert_eq!(answer.unwrap(), "echo: test query");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_with_json_context() {
    let host = Host::of(Echo::named("TestAgent"));
    let context = context(&json!({"query": "test query", "sessionId": "test-session"}));

    let answer = host.tool("TestAgent", &context).await;

    assert_eq!(answer.unwrap(), "echo: test query");
    assert_eq!(host.signals().len(), 1);
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_missing_query() {
    let host = Host::of(Echo::named("TestAgent"));

    let error = host.tool("TestAgent", &context(&json!({}))).await;

    let error = error.unwrap_err().to_string();
    assert!(
        error.contains("missing required 'query' argument"),
        "{error}"
    );
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_invalid_json() {
    let host = Host::of(Echo::named("TestAgent"));

    let answer = host
        .app
        .call_tool("TestAgent", &host.client(), "not valid json")
        .await;

    let error = answer.unwrap_err().to_string();
    assert!(error.contains("Invalid MCP context format"), "{error}");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_runtime_error() {
    let host = Host::of(Echo::failing("TestAgent"));

    let error = host
        .tool("TestAgent", &context(&json!({"query": "test query"})))
        .await;

    let error = error.unwrap_err().to_string();
    assert!(error.contains("Agent execution failed"), "{error}");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_ignores_agent_name_in_session_id() {
    let host = Host::of(Echo::named("PlantAdvisor"));
    let context = context(&json!({"query": "test query", "sessionId": "@StockAdvisor@test123"}));

    host.tool("PlantAdvisor", &context).await.unwrap();

    let entity = host.signal().entity;
    assert_eq!(entity.name(), "dafx-plantadvisor");
    assert_eq!(entity.key(), "test123");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_rejects_a_session_key_durabletask_cannot_address() {
    let host = Host::of(Echo::named("TestAgent"));
    let context = context(&json!({"query": "test query", "sessionId": "user@example.com"}));

    let error = host.tool("TestAgent", &context).await.unwrap_err();

    assert!(error.to_string().contains("Invalid session ID"), "{error}");
    assert!(host.signals().is_empty());
}

/// The key of the conversation after a call with these arguments.
async fn key(arguments: Value) -> String {
    let host = Host::of(Echo::named("TestAgent"));
    host.tool("TestAgent", &context(&arguments)).await.unwrap();
    let entity = host.signal().entity;
    assert_eq!(entity.name(), "dafx-testagent");
    entity.key().to_owned()
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_uses_plain_session_id_as_key() {
    let key = key(json!({"query": "test query", "sessionId": "simple-session-123"})).await;

    assert_eq!(key, "simple-session-123");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_accepts_legacy_thread_id() {
    let key = key(json!({"query": "test query", "threadId": "legacy-key-123"})).await;

    assert_eq!(key, "legacy-key-123");
}

#[tokio::test]
async fn test_handle_mcp_tool_invocation_prefers_session_id() {
    let arguments = json!({
        "query": "test query", "sessionId": "canonical-key", "threadId": "legacy-key",
    });

    assert_eq!(key(arguments).await, "canonical-key");
}

#[test]
fn test_health_check_includes_mcp_tool_enabled() {
    let host = Host::new(app_with(settings(true), [Echo::named("HealthAgent")]));

    let body: Value = serde_json::from_str(&host.app.health().body).unwrap();

    assert_eq!(body["agents"].as_array().unwrap().len(), 1);
    assert_eq!(body["agents"][0]["mcp_tool_enabled"], true);
}
