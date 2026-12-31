//! What a caller learns about a failure.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_mcp::AgentMcpTool;
use agent_framework_hosting_mcp::rmcp::model::{ErrorCode, ErrorData};
use agent_framework_testkit::{Act, Logs, ScriptedAgent};
use serde_json::json;

use crate::common::{call, named, recording, text};

const SECRET: &str = "secret endpoint https://internal";

fn failing(error: Error) -> AgentMcpTool {
    let agent = ScriptedAgent::new(Act::Break(Vec::new(), error));
    let agent = agent.with_info(|info| info.name = Some("agent".into()));
    AgentMcpTool::builder(AgentState::new(agent))
        .build()
        .unwrap()
}

#[tokio::test]
async fn test_agent_tool_reports_invalid_arguments_without_input_values() {
    let state = AgentState::new(named(&recording(), "agent").build().unwrap());
    let limits = json!({"type": "integer", "minimum": 1, "maximum": 8});
    let tool = AgentMcpTool::builder(state)
        .option_parameter("max_tokens", limits)
        .build()
        .unwrap();

    let arguments = json!({"task": "hello", "max_tokens": 9999});
    let error = call(&tool, "agent", &arguments).await.unwrap_err();

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    let expected = "Invalid MCP tool arguments at $.max_tokens (failed 'maximum').";
    assert_eq!(error.message, expected);
    assert_eq!(error.data, None);
}

#[tokio::test]
async fn test_agent_tool_returns_generic_error_result_on_execution_failure() {
    let logs = Logs::start();
    let tool = failing(Error::new(ErrorKind::Agent, SECRET));

    let result = call(&tool, "agent", &json!({"task": "hello"}))
        .await
        .unwrap();

    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "Error executing tool agent");
    let log = logs.texts().join("\n");
    assert!(log.contains("error_type=Agent"), "{log}");
    assert!(!log.contains(SECRET), "{log}");
}

#[tokio::test]
async fn test_agent_tool_returns_generic_error_result_when_target_factory_fails() {
    let logs = Logs::start();
    let make = async || Err::<ScriptedAgent, _>(Error::new(ErrorKind::Agent, SECRET));
    let once = AgentState::from_factory("agent", make);
    let each_time = AgentState::from_factory_each_time("agent", make);

    for state in [once, each_time] {
        let tool = AgentMcpTool::builder(state).build().unwrap();
        let result = call(&tool, "agent", &json!({"task": "hello"}))
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(true));
        assert_eq!(text(&result), "Error executing tool agent");
    }
    let log = logs.texts().join("\n");
    assert!(!log.contains(SECRET), "{log}");
}

#[tokio::test]
async fn test_agent_tool_propagates_mcp_errors_from_execution() {
    let own = ErrorData::internal_error("app-defined error", None);
    let tool = failing(Error::other(own.clone()));

    let error = call(&tool, "agent", &json!({"task": "hello"}))
        .await
        .unwrap_err();

    assert_eq!(error, own);
}
