//! A team: two agents work one after the other on the same conversation, and the reader sees each answer.

use std::sync::Arc;

use agent_framework::orchestrations::SequentialBuilder;
use agent_framework::workflows::Workflow;
use agent_framework::{AgentResponse, ChatAgent, ChatClient, Result};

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
    let writer = ChatAgent::builder(Arc::clone(client))
        .name("writer")
        .instructions("You write one short slogan for the product.")
        .build()?;
    let reviewer = ChatAgent::builder(Arc::clone(client))
        .name("reviewer")
        .instructions("You review the slogan in one sentence.")
        .build()?;
    SequentialBuilder::new([writer, reviewer])
        .intermediate_from(["writer"])
        .build()
}

#[cfg(test)]
#[path = "../../tests/team.rs"]
mod tests;
