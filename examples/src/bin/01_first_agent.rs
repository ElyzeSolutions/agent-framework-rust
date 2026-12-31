//! The first agent: a model with instructions answers one question.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient};

#[tokio::main]
async fn main() -> Result<()> {
    println!("{}", ask(examples::chat_client()?).await?);
    Ok(())
}

async fn ask(client: Arc<dyn ChatClient>) -> Result<String> {
    let agent = ChatAgent::builder_with(client)
        .name("HelloAgent")
        .instructions("You are a friendly assistant. Keep your answers brief.")
        .build()?;
    let answer = agent.run("What is the largest city in France?").await?;
    Ok(answer.text())
}

#[cfg(test)]
#[path = "../../tests/first_agent.rs"]
mod tests;
