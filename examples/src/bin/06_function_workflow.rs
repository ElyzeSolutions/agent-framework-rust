//! A workflow as one async function: one agent writes a poem, and another one reviews it.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient};
use agent_framework_workflows::{FunctionWorkflow, RunContext};

#[tokio::main]
async fn main() -> Result<()> {
    let workflow = poem_workflow(&examples::chat_client()?)?;
    let result = workflow.run("a cat that learns to code".to_owned()).await?;
    for text in result.outputs::<String>() {
        println!("{text}");
    }
    Ok(())
}

fn poem_workflow(client: &Arc<dyn ChatClient>) -> Result<FunctionWorkflow> {
    let writer = ChatAgent::builder_with(Arc::clone(client))
        .instructions("Write a four-line poem about the given topic.")
        .build()?;
    let reviewer = ChatAgent::builder_with(Arc::clone(client))
        .instructions("Review the poem in one sentence.")
        .build()?;
    let work = move |topic: String, _: RunContext| {
        let (writer, reviewer) = (writer.clone(), reviewer.clone());
        async move {
            let poem = writer.run(format!("Write a poem about: {topic}")).await?;
            let review = reviewer.run(format!("Review this poem: {poem}")).await?;
            Ok(format!("Poem:\n{poem}\n\nReview: {review}"))
        }
    };
    Ok(FunctionWorkflow::builder("poem", work).build())
}

#[cfg(test)]
#[path = "../../tests/function_workflow.rs"]
mod tests;
