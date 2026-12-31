use agent_framework_core::ToolRunner;
use agent_framework_declarative::AgentFactory;
use agent_framework_testkit::FakeClient;
use serde_json::{Value as Json, json};

/// The MCP tool of an agent, as it goes to the service. `lines` are the last lines of the tool.
fn mcp_tool(name: &str, url: &str, lines: &[&str]) -> Json {
    let mut yaml = format!(
        "
kind: Prompt
name: TestAgent
instructions: Test agent
tools:
  - kind: mcp
    name: {name}
    url: {url}
"
    );
    for line in lines {
        yaml.extend(["    ", line, "\n"]);
    }
    let factory = AgentFactory::new().client(FakeClient::default());
    let agent = factory.agent_from_yaml(&yaml).unwrap();
    let [tool] = agent.options().tools.as_slice() else {
        panic!("not one tool")
    };
    let ToolRunner::Service(json) = tool.runner() else {
        panic!("no tool of the service")
    };
    Json::Object((**json).clone())
}

const URL: &str = "https://api.example.com/mcp";

#[test]
fn test_mcp_tool_with_api_key_connection_sets_headers() {
    let lines = ["connection:", "  kind: key", "  apiKey: my-secret-api-key"];
    let tool = mcp_tool("my-mcp-tool", URL, &lines);
    let expected = json!({"Authorization": "Bearer my-secret-api-key"});
    assert_eq!(tool["headers"], expected);
}

#[test]
fn test_mcp_tool_with_remote_connection_sets_additional_properties() {
    let lines = [
        "connection:",
        "  kind: remote",
        "  authenticationMode: oauth",
        "  name: github-mcp-oauth-connection",
    ];
    let tool = mcp_tool("github-mcp", "https://api.githubcopilot.com/mcp", &lines);
    assert_eq!(tool["project_connection_id"], "github-mcp-oauth-connection");
}

#[test]
fn test_mcp_tool_with_reference_connection_sets_additional_properties() {
    let lines = [
        "connection:",
        "  kind: reference",
        "  name: my-connection-ref",
        "  target: /connections/my-connection",
    ];
    let tool = mcp_tool("ref-mcp-tool", URL, &lines);
    assert_eq!(tool["project_connection_id"], "my-connection-ref");
}

#[test]
fn test_mcp_tool_with_anonymous_connection_no_headers_or_properties() {
    let tool = mcp_tool("anon-mcp-tool", URL, &["connection:", "  kind: anonymous"]);
    let expected = json!({"type": "mcp", "server_label": "anon-mcp-tool", "server_url": URL});
    assert_eq!(tool, expected);
}

#[test]
fn test_mcp_tool_without_connection_preserves_existing_behavior() {
    let tool = mcp_tool("simple-mcp-tool", URL, &["approvalMode: never"]);
    let expected = json!({
        "type": "mcp",
        "server_label": "simple-mcp-tool",
        "server_url": URL,
        "require_approval": "never",
    });
    assert_eq!(tool, expected);
}

#[test]
fn test_mcp_tool_with_remote_connection_with_endpoint() {
    let lines = [
        "connection:",
        "  kind: remote",
        "  authenticationMode: oauth",
        "  name: my-oauth-connection",
        "  endpoint: https://auth.example.com",
    ];
    let tool = mcp_tool("endpoint-mcp-tool", URL, &lines);
    assert_eq!(tool["project_connection_id"], "my-oauth-connection");
    assert_eq!(tool["server_url"], URL);
}
