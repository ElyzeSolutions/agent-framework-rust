//! What a caller learns about the tool.

use agent_framework_core::types::{ErrorKind, Role};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_mcp::AgentMcpTool;
use serde_json::json;

use crate::common::{arguments, named, recording};

#[tokio::test]
async fn test_agent_tool_generates_schema_from_agent_with_overrides() {
    let agent = named(&recording(), "Research Agent").description("Agent description");
    let effort = json!({"type": "string", "enum": ["low", "medium", "high"]});
    let tool = AgentMcpTool::builder(AgentState::new(agent.build().unwrap()))
        .name("research")
        .description("Tool description")
        .argument("prompt")
        .argument_description("Research request")
        .parameter("audience", json!({"type": "string"}))
        .required(["audience"])
        .option_parameter("reasoning_effort", effort.clone())
        .build()
        .unwrap();

    let list = tool.list_tools().await.unwrap();

    let list = serde_json::to_value(list).unwrap();
    let expected = json!({
        "resultType": "complete",
        "tools": [{
            "name": "research",
            "description": "Tool description",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "Research request"},
                    "audience": {"type": "string"},
                    "reasoning_effort": effort,
                },
                "required": ["prompt", "audience"],
                "additionalProperties": false,
            },
        }],
    });
    assert_eq!(list, expected);

    let given = arguments(&json!({
        "prompt": "Investigate MCP",
        "audience": "developers",
        "reasoning_effort": "high",
    }));
    let run = tool.mcp_to_run(given.as_ref()).unwrap();
    assert_eq!(run.input[0].role, Role::USER);
    assert_eq!(run.input[0].text(), "Investigate MCP");
    let options = serde_json::to_value(&run.options.extra).unwrap();
    assert_eq!(options, json!({"reasoning_effort": "high"}));
}

#[tokio::test]
async fn test_agent_tool_uses_agent_metadata_by_default() {
    let agent = named(&recording(), "Research Agent").description("Agent description");
    let state = AgentState::new(agent.build().unwrap());
    let tool = AgentMcpTool::builder(state).build().unwrap();

    let definition = tool.definition().await.unwrap();

    assert_eq!(definition.name, "Research_Agent");
    assert_eq!(definition.description.as_deref(), Some("Agent description"));
}

#[test]
fn test_agent_tool_rejects_undefined_session_parameter() {
    let state = AgentState::new(named(&recording(), "agent").build().unwrap());
    let tool = AgentMcpTool::builder(state).session_parameter("session_id");

    let error = tool.build().unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("session_id_parameter"));
}

#[tokio::test]
async fn test_agent_tool_always_requires_session_parameter() {
    let state = AgentState::new(named(&recording(), "agent").build().unwrap());
    let tool = AgentMcpTool::builder(state)
        .parameter("session_id", json!({"type": "string"}))
        .session_parameter("session_id")
        .build()
        .unwrap();

    let definition = tool.definition().await.unwrap();

    assert_eq!(
        definition.input_schema["required"],
        json!(["task", "session_id"])
    );
}

/// Python finds the mistake at the first call. Here the program learns it at the start, and there is no tool that always fails.
#[test]
fn test_agent_tool_reports_invalid_schema_configuration_as_error_result() {
    let client = recording();
    let state = AgentState::new(named(&client, "agent").build().unwrap());
    let tool =
        AgentMcpTool::builder(state).option_parameter("max_tokens", json!({"type": "unsupported"}));

    let error = tool.build().unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("schema"), "{error}");
    assert_eq!(client.calls(), 0);
}
