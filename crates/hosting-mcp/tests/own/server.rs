//! A server with several tools.

use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_mcp::rmcp::model::{CallToolRequestParams, ErrorCode};
use agent_framework_hosting_mcp::rmcp::service::{RoleClient, RunningService, ServiceError};
use agent_framework_hosting_mcp::rmcp::{ServerHandler as _, ServiceExt as _};
use agent_framework_hosting_mcp::{AgentMcpServer, AgentMcpTool, McpOwnerRule};
use agent_framework_testkit::{Act, ScriptedAgent, agent_update, in_time};

use crate::common::{ana, text};

fn tool(name: &str, agent: &ScriptedAgent) -> AgentMcpTool {
    let tool = AgentMcpTool::builder(AgentState::new(agent.clone())).name(name);
    tool.description("d").build().unwrap()
}

/// A client of a server for this owner.
async fn connect(server: AgentMcpServer) -> RunningService<RoleClient, ()> {
    let (here, there) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let running = server.serve(there).await.unwrap();
        let _ = running.waiting().await;
    });
    in_time(().serve(here)).await.unwrap()
}

fn asking(name: &'static str) -> CallToolRequestParams {
    let mut call = CallToolRequestParams::new(name);
    let task = ("task".to_owned(), "hello".into());
    call.arguments = Some([task].into_iter().collect());
    call
}

#[test]
fn two_tools_with_one_name_are_refused() {
    let agent = ScriptedAgent::saying("ok");
    let tools = [tool("a", &agent), tool("b", &agent), tool("a", &agent)];
    let error = AgentMcpServer::new(tools, McpOwnerRule::new(|_| None)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn each_tool_has_its_own_agent() {
    let tools = [
        tool("first", &ScriptedAgent::saying("one")),
        tool("second", &ScriptedAgent::saying("two")),
    ];
    let server = AgentMcpServer::new(tools, McpOwnerRule::new(|_| Some(ana()))).unwrap();
    let server = server.about("my-server", "7");
    assert_eq!(server.get_info().server_info.name, "my-server");
    let client = connect(server).await;

    let list = in_time(client.list_tools(None)).await.unwrap();
    let names: Vec<_> = list.tools.iter().map(|tool| &*tool.name).collect();
    assert_eq!(names, ["first", "second"]);
    for (name, expected) in [("first", "one"), ("second", "two")] {
        let result = in_time(client.call_tool(asking(name))).await.unwrap();
        assert_eq!(text(&result), expected);
    }
    let error = in_time(client.call_tool(asking("third")))
        .await
        .unwrap_err();
    let ServiceError::McpError(error) = error else {
        panic!("{error}");
    };
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
}

#[tokio::test]
async fn a_call_without_an_owner_is_refused() {
    let agent = ScriptedAgent::saying("ok");
    let rule = McpOwnerRule::new(|_| Owner::new("").ok());
    let client = connect(AgentMcpServer::new([tool("a", &agent)], rule).unwrap()).await;

    assert!(in_time(client.list_tools(None)).await.is_err());
    assert!(in_time(client.call_tool(asking("a"))).await.is_err());
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn a_client_that_goes_away_stops_its_run() {
    let agent = ScriptedAgent::new(Act::Endless(Box::new(agent_update(
        Some("m"),
        vec![Content::text("a")],
    ))));
    let rule = McpOwnerRule::new(|_| Some(ana()));
    let client = connect(AgentMcpServer::new([tool("a", &agent)], rule).unwrap()).await;

    let peer = client.peer().clone();
    let call = tokio::spawn(async move { peer.call_tool(asking("a")).await });
    in_time(agent.until_open(1)).await;
    // The client takes its call back.
    call.abort();
    in_time(agent.until_open(0)).await;
}
