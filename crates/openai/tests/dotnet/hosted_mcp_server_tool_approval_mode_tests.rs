//! `HostedMcpServerToolApprovalModeTests.cs`

use agent_framework_openai::request::{HostedMcpServer, McpApproval};
use serde_json::json;

use crate::requests::one_tool;

#[test]
fn serialization_always_require_roundtrips() {
    let tool = HostedMcpServer {
        name: "docs".into(),
        url: "https://example.com/mcp".into(),
        approval: Some(McpApproval::Always),
        ..HostedMcpServer::default()
    };
    assert_eq!(
        one_tool(tool),
        json!({
            "type": "mcp",
            "server_label": "docs",
            "server_url": "https://example.com/mcp",
            "require_approval": "always",
        })
    );
}
