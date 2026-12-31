use agent_framework_github_copilot::CopilotOptions;
use agent_framework_github_copilot::copilot_sdk::McpServerConfig;
use serde_json::{Value, json};

use super::{created, resumed};

fn options(servers: &Value) -> CopilotOptions {
    let servers = servers.as_object().unwrap().iter();
    let servers = servers.map(|(name, server)| {
        let server: McpServerConfig = serde_json::from_value(server.clone()).unwrap();
        (name.clone(), server)
    });
    CopilotOptions {
        mcp_servers: Some(servers.collect()),
        ..CopilotOptions::default()
    }
}

#[tokio::test]
async fn test_mcp_servers_passed_to_create_session() {
    let servers = json!({
        "filesystem": {
            "type": "stdio",
            "command": "npx",
            "args": ["-y", "@modelcontextprotocol/server-filesystem", "."],
            "tools": ["*"],
        },
        "remote": { "type": "http", "url": "https://example.com/mcp", "tools": ["*"] },
    });
    let sent = created(options(&servers), CopilotOptions::default()).await;
    let sent = &sent["mcp"]["servers"];
    assert_eq!(sent["filesystem"]["command"], "npx");
    assert_eq!(sent["remote"]["url"], "https://example.com/mcp");
}

#[tokio::test]
async fn test_mcp_servers_passed_to_resume_session() {
    let server = json!({ "type": "stdio", "command": "echo", "args": ["hello"], "tools": ["*"] });
    let servers = options(&json!({ "test-server": server }));
    let sent = resumed(servers, CopilotOptions::default()).await;
    assert_eq!(sent["mcp"]["servers"]["test-server"]["command"], "echo");
}

#[tokio::test]
async fn test_session_config_excludes_mcp_servers_when_not_set() {
    let sent = created(CopilotOptions::default(), CopilotOptions::default()).await;
    assert_eq!(sent["mcp"].get("servers"), None);
}
