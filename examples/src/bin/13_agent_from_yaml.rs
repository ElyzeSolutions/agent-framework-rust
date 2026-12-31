//! An agent from a YAML file. The file names a tool, and only this program can say which function that is.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient, Tool};
use agent_framework_declarative::AgentFactory;
use schemars::JsonSchema;
use serde::Deserialize;

const DEFINITION: &str = include_str!("../../definitions/weather_agent.yaml");

#[derive(Deserialize, JsonSchema)]
struct Place {
    location: String,
    unit: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("{}", ask(examples::chat_client()?).await?);
    Ok(())
}

async fn ask(client: Arc<dyn ChatClient>) -> Result<String> {
    let weather = Tool::new("get_weather", "Get the weather.", async |place: Place| {
        let unit = place.unit.unwrap_or_else(|| "celsius".to_owned());
        format!("The weather in {} is 21 degrees {unit}.", place.location)
    });
    let agent = AgentFactory::new()
        .shared_client(client)
        .binding("get_weather", weather)
        .agent_from_yaml(DEFINITION)?;
    let answer = agent
        .run("What is the weather in Amsterdam, in celsius?")
        .await?;
    Ok(answer.text())
}

#[cfg(test)]
#[path = "../../tests/agent_from_yaml.rs"]
mod tests;
