//! Which errors mean "not there", and which ones the program must see.

use std::time::Duration;

use agent_framework_mcp::McpError;
use agent_framework_skills::Skill as _;
use serde_json::json;

use super::support::{BOTH_MISSING, failing, failure, server_without, skill, skills};

const LOST: McpError = McpError::Closed;
const LATE: McpError = McpError::TimedOut(Duration::from_secs(1));

async fn check_source(error: McpError) {
    assert_eq!(failure(&failing(error.clone())).await, error);
}

async fn check_resource(error: McpError) {
    let skill = skill(failing(error.clone()).server());
    let Err(found) = skill.resource("references/file.md").await else {
        panic!("the program must see {error:?}");
    };
    assert_eq!(found.downcast_ref::<McpError>(), Some(&error));
}

#[tokio::test]
async fn test_index_method_not_found_returns_empty() {
    let fake = failing(McpError::rpc(-32601, "Method not found"));
    assert!(skills(&fake).await.is_empty());
}

#[tokio::test]
async fn test_index_resource_not_found_returns_empty() {
    for missing in BOTH_MISSING {
        assert!(skills(&server_without(missing, [])).await.is_empty());
    }
}

#[tokio::test]
async fn test_index_invalid_params_propagates() {
    let more = json!({"uri": "skill://index.json", "reason": "malformed request"});
    for data in [None, Some(more)] {
        let message = "Invalid params".into();
        check_source(McpError::Rpc {
            code: -32602,
            message,
            data,
        })
        .await;
    }
}

#[tokio::test]
async fn test_index_internal_error_propagates() {
    check_source(McpError::rpc(-32603, "Internal error")).await;
}

#[tokio::test]
async fn test_index_connection_closed_propagates() {
    check_source(McpError::rpc(-32000, "Connection closed")).await;
}

#[tokio::test]
async fn test_index_generic_error_code_propagates() {
    check_source(McpError::rpc(0, "Some handler error")).await;
}

#[tokio::test]
async fn test_index_non_mcp_error_propagates() {
    check_source(LOST).await;
}

#[tokio::test]
async fn test_index_timeout_error_propagates() {
    check_source(LATE).await;
}

#[tokio::test]
async fn test_get_resource_internal_error_propagates() {
    check_resource(McpError::rpc(-32603, "Server crashed")).await;
}

#[tokio::test]
async fn test_get_resource_not_found_returns_none() {
    for missing in BOTH_MISSING {
        let skill = skill(server_without(missing, []).server());
        assert!(
            skill
                .resource("references/file.md")
                .await
                .unwrap()
                .is_none()
        );
    }
}

#[tokio::test]
async fn test_get_resource_connection_error_propagates() {
    check_resource(LOST).await;
}

#[tokio::test]
async fn test_get_resource_timeout_error_propagates() {
    check_resource(LATE).await;
}

#[tokio::test]
async fn test_get_resource_generic_mcp_error_propagates() {
    check_resource(McpError::rpc(0, "Handler error")).await;
}
