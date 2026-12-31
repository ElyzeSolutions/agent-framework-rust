//! `tests/hosting_mcp/test_agent_tool.py`

mod errors;
mod pauses;
mod schema;
pub mod validation;

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_mcp::AgentMcpTool;
use agent_framework_hosting_mcp::rmcp::model::ErrorCode;
use serde_json::json;

use crate::common::{Store, ana, call, call_as, named, recording, text, texts};

#[tokio::test]
async fn test_agent_tool_runs_with_agent_state_session() {
    let client = recording();
    let agent = named(&client, "session-agent").build().unwrap();
    let state = AgentState::new(agent);
    let tool = AgentMcpTool::builder(state.clone())
        .parameter("session_id", json!({"type": "string"}))
        .required(["session_id"])
        .session_parameter("session_id")
        .build()
        .unwrap();

    for (task, answer) in [("first", "response: first"), ("second", "response: second")] {
        let arguments = json!({"task": task, "session_id": "session-1"});
        let result = call(&tool, "session-agent", &arguments).await.unwrap();
        assert_eq!(result.is_error, Some(false));
        assert_eq!(text(&result), answer);
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["resultType"], "complete");
    }

    let calls = texts(&client);
    assert_eq!(calls[0], ["first"]);
    assert_eq!(calls[1], ["first", "response: first", "second"]);
    let key = state.key(&ana(), "session-1").unwrap();
    let saved = state.session_store().load(&key).await.unwrap();
    assert!(saved.is_some());
}

#[tokio::test]
async fn test_agent_tool_unknown_tool_name() {
    let client = recording();
    let store = Store::new();
    let state = AgentState::new(named(&client, "agent").build().unwrap());
    let tool = AgentMcpTool::builder(state.sessions(Arc::<Store>::clone(&store) as _))
        .parameter("session_id", json!({"type": "string"}))
        .session_parameter("session_id")
        .name("available_tool")
        .build()
        .unwrap();

    let error = call(&tool, "made_up_tool", &json!(null)).await.unwrap_err();

    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert!(error.message.contains("Unknown MCP tool"), "{error}");
    let rest = store.take_calls();
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_agent_tool_rejects_invalid_runtime_session_id() {
    let client = recording();
    let store = Store::new();
    let state = AgentState::new(named(&client, "agent").build().unwrap());
    let tool = AgentMcpTool::builder(state.sessions(Arc::<Store>::clone(&store) as _))
        .parameter("session_id", json!({"type": "string"}))
        .session_parameter("session_id")
        .build()
        .unwrap();

    for arguments in [
        json!({"task": "hello"}),
        json!({"task": "hello", "session_id": ""}),
    ] {
        let error = call(&tool, "agent", &arguments).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    }
    let rest = store.take_calls();
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_agent_tool_scopes_sessions_by_owner() {
    let client = recording();
    let state = AgentState::new(named(&client, "agent").build().unwrap());
    let tool = AgentMcpTool::builder(state)
        .parameter("session_id", json!({"type": "string"}))
        .session_parameter("session_id")
        .build()
        .unwrap();
    let (ana, ben) = (ana(), Owner::new("ben").unwrap());

    for (owner, task) in [(&ana, "a-first"), (&ben, "b-first"), (&ana, "a-second")] {
        let arguments = json!({"task": task, "session_id": "shared"});
        call_as(&tool, owner, "agent", &arguments).await.unwrap();
    }

    let expected = [
        vec!["a-first"],
        vec!["b-first"],
        vec!["a-first", "response: a-first", "a-second"],
    ];
    assert_eq!(texts(&client), expected);
}

/// Each call has an owner, so the tool never sees an empty one.
#[test]
fn test_agent_tool_rejects_empty_session_owner() {
    let error = Owner::new("").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("owner"), "{error}");
}

/// The type of the arguments has only one form in Rust. What stays is the name of the argument.
#[tokio::test]
async fn test_agent_tool_accepts_mapping_arguments() {
    for name in ["task", "prompt"] {
        let client = recording();
        let state = AgentState::new(named(&client, "agent").build().unwrap());
        let tool = AgentMcpTool::builder(state).argument(name).build().unwrap();

        let result = call(&tool, "agent", &json!({name: "hello"})).await.unwrap();

        assert_eq!(result.is_error, Some(false));
        assert_eq!(texts(&client), [["hello"]]);
    }
}
