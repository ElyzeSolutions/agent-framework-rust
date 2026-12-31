//! Tools of an MCP server: the agent reads the documentation of Microsoft.
//!
//! `MCP_URL` names another server.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient};
use agent_framework_mcp::McpServer;

#[tokio::main]
async fn main() -> Result<()> {
    let url = std::env::var("MCP_URL");
    let url = url.unwrap_or_else(|_| "https://learn.microsoft.com/api/mcp".to_owned());
    println!("{}", ask(examples::chat_client()?, &url).await?);
    Ok(())
}

async fn ask(client: Arc<dyn ChatClient>, url: &str) -> Result<String> {
    // Each tool of this server can run without a question. For a server that changes something, set `approval`.
    let docs = McpServer::http("docs", url).build()?;
    let agent = ChatAgent::builder_with(client)
        .instructions("You answer questions about the documentation. Search before you answer.")
        .tool_source(docs)
        .build()?;
    let answer = agent
        .run("How do I create an Azure storage account with the CLI?")
        .await?;
    // Closes the connection to the server.
    agent.close().await?;
    Ok(answer.text())
}

#[cfg(test)]
#[path = "../../tests/mcp.rs"]
mod tests;
