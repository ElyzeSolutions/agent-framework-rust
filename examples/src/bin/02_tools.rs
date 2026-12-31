//! An agent with a tool: the model calls a function of this program.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient, Tool};
use schemars::JsonSchema;
use serde::Deserialize;

/// The arguments of the tool. The model sees their names, types and descriptions.
#[derive(Deserialize, JsonSchema)]
struct Place {
    /// The city, for example Seattle.
    location: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("{}", ask(examples::chat_client()?).await?);
    Ok(())
}

async fn ask(client: Arc<dyn ChatClient>) -> Result<String> {
    let weather = Tool::new(
        "get_weather",
        "Get the weather for a given location.",
        async |place: Place| format!("The weather in {} is sunny.", place.location),
    );
    let agent = ChatAgent::builder_with(client)
        .instructions("Use the weather tool to answer questions.")
        .tools(weather)
        .build()?;
    let answer = agent.run("What is the weather like in Seattle?").await?;
    Ok(answer.text())
}

#[cfg(test)]
#[path = "../../tests/tools.rs"]
mod tests;
