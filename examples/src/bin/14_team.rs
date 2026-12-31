//! A team: two agents work one after the other on the same conversation, and the reader sees each answer.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Result};
use agent_framework_core::{Agent, ChatClient};
use agent_framework_orchestrations::SequentialBuilder;
use agent_framework_workflows::Workflow;

#[tokio::main]
async fn main() -> Result<()> {
    let team = slogan_team(&examples::chat_client()?)?;
    let result = team
        .run("Write a slogan for a new electric bicycle.".to_owned())
        .await?;
    for answer in result.intermediate_outputs::<AgentResponse>() {
        println!("Writer: {answer}");
    }
    for answer in result.outputs::<AgentResponse>() {
        println!("Reviewer: {answer}");
    }
    Ok(())
}

fn slogan_team(client: &Arc<dyn ChatClient>) -> Result<Workflow> {
    let agent = |name: &str, instructions: &str| -> Result<Arc<dyn Agent>> {
        let agent = ChatAgent::builder_with(Arc::clone(client)).name(name);
        Ok(Arc::new(agent.instructions(instructions).build()?))
    };
    let writer = agent("writer", "You write one short slogan for the product.")?;
    let reviewer = agent("reviewer", "You review the slogan in one sentence.")?;
    SequentialBuilder::new([writer, reviewer])
        .intermediate_from(["writer"])
        .build()
}

#[cfg(test)]
#[path = "../../tests/team.rs"]
mod tests;
