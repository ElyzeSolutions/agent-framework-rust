//! A server: each program that knows the Responses API of OpenAI can ask this agent.
//!
//! ```bash
//! curl http://127.0.0.1:8088/v1/responses -H "Content-Type: application/json" -d '{"input": "Hello"}'
//! ```

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::ChatClient;
use agent_framework_core::types::Result;
use agent_framework_hosting::web::{OwnerRule, WebLimits};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_openai::responses::ResponsesServer;
use axum::Router;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let service = service(examples::chat_client()?)?;
    let listener = TcpListener::bind("127.0.0.1:8088").await?;
    println!("The agent waits at http://{}/v1", listener.local_addr()?);
    axum::serve(listener, service).await?;
    Ok(())
}

fn service(client: Arc<dyn ChatClient>) -> Result<Router> {
    let agent = ChatAgent::builder_with(client)
        .name("Guide")
        .instructions("You are a friendly assistant. Keep your answers brief.")
        .build()?;
    // Conversations belong to an owner. This server is for one person on this computer. A server for several people finds the owner in
    // the sign-in of the request.
    let owner = OwnerRule::new(|_| Owner::new("me").ok());
    let responses = ResponsesServer::new(AgentState::new(agent));
    let routes = responses.router(owner, WebLimits::default());
    Ok(Router::new().nest("/v1", routes))
}

#[cfg(test)]
#[path = "../../tests/server.rs"]
mod tests;
