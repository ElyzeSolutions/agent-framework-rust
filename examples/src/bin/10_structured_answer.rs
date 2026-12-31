//! A structured answer: the model fills a Rust type.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{AgentExt, ChatClient, ChatOptions, ResponseFormat};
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
    let agent = ChatAgent::builder_with(client)
        .instructions("You describe cities in a structured format.")
        .build()?;
    let options = ChatOptions {
        response_format: Some(ResponseFormat::of::<City>()),
        ..ChatOptions::default()
    };
    let answer = agent
        .run("Tell me about Paris, France.")
        .options(options)
        .await?;
    let city = answer.parse()?;
    // There is no value when the model refused.
    city.ok_or_else(|| Error::new(ErrorKind::InvalidValue, "The model gave no answer."))
}

#[cfg(test)]
#[path = "../../tests/structured_answer.rs"]
mod tests;
