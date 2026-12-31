//! A workflow from a YAML file, with a condition, formulas and an agent.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::ChatClient;
use agent_framework_core::types::Result;
use agent_framework_declarative::WorkflowFactory;
use serde_json::json;

const DEFINITION: &str = include_str!("../../definitions/greeting_workflow.yaml");

#[tokio::main]
async fn main() -> Result<()> {
    let name = std::env::args().nth(1).unwrap_or_default();
    for text in greet(examples::chat_client()?, &name).await? {
        println!("{text}");
    }
    Ok(())
}

async fn greet(client: Arc<dyn ChatClient>, name: &str) -> Result<Vec<String>> {
    let poet = ChatAgent::builder_with(client)
        .instructions("Write a two-line poem for the person.")
        .build()?;
    let workflow = WorkflowFactory::new()
        .agent("Poet", poet)
        .workflow_from_yaml(DEFINITION)?;
    let result = workflow.run(json!({"name": name})).await?;
    Ok(result.outputs())
}

#[cfg(test)]
#[path = "../../tests/workflow_from_yaml.rs"]
mod tests;
