//! A structured answer: the model fills a Rust type.

use std::sync::Arc;

use agent_framework::{AgentExt, ChatAgent, ChatClient, Error, ErrorKind, Result};
use schemars::JsonSchema;
use serde::Deserialize;

/// The form of the answer.
#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct City {
    /// The name of the city.
    name: String,
    /// One sentence about the city.
    description: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let city = ask(examples::chat_client()?).await?;
    println!("{}: {}", city.name, city.description);
    Ok(())
}

async fn ask(client: Arc<dyn ChatClient>) -> Result<City> {
    let agent = ChatAgent::builder(client)
        .instructions("You describe cities in a structured format.")
        .build()?;
    let question = "Tell me about Paris, France.";
    let city = agent.run(question).typed::<City>().await?;
    // There is no value when the model refused.
    city.value
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "The model gave no answer."))
}

#[cfg(test)]
#[path = "../../tests/structured_answer.rs"]
mod tests;
