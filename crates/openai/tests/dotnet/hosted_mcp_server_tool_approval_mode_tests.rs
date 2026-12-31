//! `HostedMcpServerToolApprovalModeTests.cs`

use agent_framework_openai::request::{McpApproval, McpServer};
use serde_json::json;

use crate::requests::one_tool;

#[test]
fn serialization_always_require_roundtrips() {
    let tool = McpServer {
        name: "docs".into(),
        url: "https://example.com/mcp".into(),
        approval: Some(McpApproval::Always),
        ..McpServer::default()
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
