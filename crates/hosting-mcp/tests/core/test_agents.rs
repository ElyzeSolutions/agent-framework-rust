//! `tests/core/test_agents.py`: `Agent.as_mcp_server`.
#![allow(
    deprecated,
    reason = "clients of protocol 2025-11-25 and 2026-07-28 still read log messages"
)]

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_hosting::Owner;
use agent_framework_hosting_mcp::rmcp::model::{
    CallToolRequestParams, ClientInfo, LoggingLevel, LoggingMessageNotificationParam,
    ProtocolVersion, SetLevelRequestParams,
};
use agent_framework_hosting_mcp::rmcp::service::{
    ClientLifecycleMode, NotificationContext, RoleClient, RunningService,
    serve_client_with_lifecycle,
};
use agent_framework_hosting_mcp::rmcp::{ClientHandler, ServerHandler as _, ServiceExt as _};
use agent_framework_hosting_mcp::{AgentMcpServer, McpOwnerRule};
use agent_framework_testkit::{FakeClient, in_time};
use serde_json::{Value, json};

type Received = Arc<Mutex<Vec<(LoggingLevel, Value)>>>;

/// A client that keeps the log messages of the server.
#[derive(Clone, Default)]
struct Reader(Received);

impl ClientHandler for Reader {
    fn get_info(&self) -> ClientInfo {
        ClientInfo::default()
    }

    async fn on_logging_message(
        &self,
        message: LoggingMessageNotificationParam,
        _: NotificationContext<RoleClient>,
    ) {
        self.0.lock().unwrap().push((message.level, message.data));
    }
}

fn server() -> AgentMcpServer {
    let agent = ChatAgent::builder(FakeClient::default()).name("TestAgent");
    let agent = agent.description("Test agent for MCP").build().unwrap();
    let me = McpOwnerRule::one(Owner::new("me").unwrap());
    AgentMcpServer::of_agent(agent, me).unwrap()
}

async fn connect(
    server: AgentMcpServer,
    reader: Reader,
    mode: ClientLifecycleMode,
) -> RunningService<RoleClient, Reader> {
    let (here, there) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let running = server.serve(there).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = serve_client_with_lifecycle(reader, here, mode);
    in_time(client).await.unwrap()
}

fn hello() -> CallToolRequestParams {
    let mut call = CallToolRequestParams::new("TestAgent");
    call.arguments = json!({"task": "hello"}).as_object().cloned();
    call
}

#[tokio::test]
async fn test_chat_agent_as_mcp_server_basic() {
    let server = server().instructions("Ask it anything.");
    assert_eq!(
        server.get_info().instructions.as_deref(),
        Some("Ask it anything.")
    );
    let modes = [
        (
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
            "2026-07-28",
        ),
        (ClientLifecycleMode::Initialize, "2025-11-25"),
    ];
    for (mode, version) in modes {
        let client = connect(server.clone(), Reader::default(), mode).await;
        let tools = in_time(client.list_tools(None)).await.unwrap().tools;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "TestAgent");
        assert_eq!(tools[0].description.as_deref(), Some("Test agent for MCP"));
        let result = in_time(client.call_tool(hello())).await.unwrap();
        assert_ne!(result.is_error, Some(true));
        let text = &result.content[0].as_text().unwrap().text;
        assert_eq!(text, "test response - hello");
        let spoken = client.peer_info().unwrap().protocol_version.clone();
        assert_eq!(spoken.as_str(), version);
    }
}

/// In Python the client also changes the log of the program. Here it changes only what it gets.
#[tokio::test]
async fn test_agent_as_mcp_server_registers_and_forwards_logging() {
    let reader = Reader::default();
    assert!(server().get_info().capabilities.logging.is_some());
    let client = connect(server(), reader.clone(), ClientLifecycleMode::Initialize).await;
    let level = SetLevelRequestParams::new(LoggingLevel::Warning);
    in_time(client.set_level(level)).await.unwrap();
    // The answer to a second request comes after all messages of the first one.
    in_time(client.list_tools(None)).await.unwrap();
    let received = reader.0.lock().unwrap().clone();
    let expected = (LoggingLevel::Warning, json!("Log level set to warning"));
    assert_eq!(received, [expected]);
}

/// Python sends the messages of the level `debug` also to a client that asked for `notice`. Here the client gets what it asked for.
#[tokio::test]
async fn test_agent_as_mcp_server_legacy_client_receives_log_messages() {
    let reader = Reader::default();
    let server = server();
    let client = connect(
        server.clone(),
        reader.clone(),
        ClientLifecycleMode::Initialize,
    )
    .await;
    // Nobody asked for messages yet.
    in_time(client.list_tools(None)).await.unwrap();
    for level in [LoggingLevel::Notice, LoggingLevel::Debug] {
        let level = SetLevelRequestParams::new(level);
        in_time(client.set_level(level)).await.unwrap();
        in_time(client.list_tools(None)).await.unwrap();
    }
    in_time(client.call_tool(hello())).await.unwrap();
    in_time(client.list_tools(None)).await.unwrap();
    let received = std::mem::take(&mut *reader.0.lock().unwrap());
    let debug = |text: &str| (LoggingLevel::Debug, json!(text));
    let expected = [
        (LoggingLevel::Notice, json!("Log level set to notice")),
        debug("Log level set to debug"),
        debug("Agent tool: TestAgent"),
        debug("Calling tool: TestAgent"),
        debug("Tool ended: TestAgent"),
        debug("Agent tool: TestAgent"),
    ];
    assert_eq!(received, expected);

    // Another client of the same server did not ask.
    let other = connect(server, reader.clone(), ClientLifecycleMode::Initialize).await;
    in_time(other.list_tools(None)).await.unwrap();
    in_time(other.list_tools(None)).await.unwrap();
    assert_eq!(reader.0.lock().unwrap().len(), 0);
}
