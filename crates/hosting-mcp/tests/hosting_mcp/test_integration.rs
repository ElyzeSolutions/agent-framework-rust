//! `tests/hosting_mcp/test_integration.py`

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::AgentState;
use agent_framework_hosting::web::{OwnerRule, WebLimits};
use agent_framework_hosting_mcp::{AgentMcpServer, AgentMcpTool, McpHosts, McpOwnerRule};
use agent_framework_mcp::McpServer;
use agent_framework_testkit::{FakeClient, in_time};
use axum::Router;
use serde_json::json;
use tokio::net::TcpListener;

use crate::common::{ana, named};

/// An agent behind a real address, and the client of the framework that calls it.
#[tokio::test]
async fn test_mcp_tool_calls_locally_hosted_agent() {
    let model = FakeClient::default();
    let agent = named(&model, "HostedAgent").description("Hosted test agent.");
    let tool = AgentMcpTool::builder(AgentState::new(agent.build().unwrap()))
        .name("run_agent")
        .option_parameter("reasoning_effort", json!({"type": "string"}))
        .build()
        .unwrap();
    let server = AgentMcpServer::new([tool], McpOwnerRule::new(|_| None)).unwrap();
    let owner = OwnerRule::new(|_| Some(ana()));
    let router = server.router(owner, McpHosts::local(), WebLimits::default());
    let router = Router::new().nest_service("/mcp", router);
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let site = tokio::spawn(async move { axum::serve(listener, router).await });

    let client = McpServer::http("hosted_agent", format!("http://127.0.0.1:{port}/mcp"));
    let client = client.build().unwrap();
    let values = Values::new();
    let result = in_time(async {
        let tools = client.tools(&values, None).await.unwrap();
        assert_eq!(tools.len(), 1);
        let arguments = json!({"task": "hello through MCP", "reasoning_effort": "low"});
        let arguments: JsonMap = arguments.as_object().unwrap().clone();
        client.call_tool("run_agent", arguments, &values).await
    });
    let result = result.await.unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].as_text(),
        Some("test response - hello through MCP")
    );
    let requests = model.requests();
    assert_eq!(requests[0].options.extra["reasoning_effort"], "low");
    site.abort();
}
