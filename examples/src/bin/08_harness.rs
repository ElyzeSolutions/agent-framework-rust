//! An agent for long tasks: the harness gives it a todo list, modes for planning and for work, and more.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient, Session};
use agent_framework_harness::HarnessBuilder;

#[tokio::main]
async fn main() -> Result<()> {
    for answer in plan(examples::chat_client()?).await? {
        println!("{answer}\n");
    }
    Ok(())
}

async fn plan(client: Arc<dyn ChatClient>) -> Result<Vec<String>> {
    let agent = HarnessBuilder::with_client(client)
        .agent(|agent| agent.instructions("Help users plan and complete multi-step tasks."))
        .without_file_memory()
        .without_web_search()
        .build()?;
    let session = Session::new();
    let mut answers = Vec::new();
    for task in [
        "Plan a weekend trip to Seattle.",
        "Turn that plan into a checklist.",
    ] {
        answers.push(agent.run(task).session(&session).await?.text());
    }
    Ok(answers)
}

#[cfg(test)]
#[path = "../../tests/harness.rs"]
mod tests;
