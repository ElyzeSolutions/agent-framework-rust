//! A server: other programs can ask the agent over HTTP, with the A2A protocol.
//!
//! The card of the agent is at `http://127.0.0.1:8080/.well-known/agent-card.json`.

use std::sync::Arc;

use agent_framework_a2a::protocol::{AgentCapabilities, AgentInterface};
use agent_framework_a2a::{A2AExecutor, A2AServer, CardBuilder};
use agent_framework_agent::ChatAgent;
use agent_framework_core::ChatClient;
use agent_framework_core::types::Result;
use axum::Router;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:8080").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let service = service(examples::chat_client()?, &address).await?;
    println!("The agent waits at {address}. Stop it with Ctrl+C.");
    axum::serve(listener, service).await?;
    Ok(())
}

/// The server checks no sign-in. Put a layer of your own around it before you open it to others.
async fn service(client: Arc<dyn ChatClient>, address: &str) -> Result<Router> {
    let agent = ChatAgent::builder_with(client)
        .name("Guide")
        .description("Answers short questions.")
        .instructions("You are a friendly assistant. Keep your answers brief.")
        .build()?;
    let card = CardBuilder::new(&agent, "1.0.0")
        .interface(AgentInterface::new(address, "JSONRPC"))
        .capabilities(AgentCapabilities {
            streaming: Some(true),
            ..AgentCapabilities::default()
        })
        .build()
        .await?;
    let executor = A2AExecutor::builder(agent).build()?;
    Ok(A2AServer::builder(executor).card(card).build().router())
}

#[cfg(test)]
#[path = "../../tests/server.rs"]
mod tests;
