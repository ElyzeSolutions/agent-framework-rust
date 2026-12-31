//! A workflow as a graph: the first executor sends its result to the second one, and the second one gives the output.
//!
//! It needs no model.

use agent_framework_core::types::Result;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};

#[tokio::main]
async fn main() -> Result<()> {
    let workflow = text_workflow()?;
    let result = workflow.run("hello world".to_owned()).await?;
    println!("{}", result.outputs::<String>().join("\n"));
    println!("\n{}", workflow.drawing().to_mermaid());
    Ok(())
}

fn text_workflow() -> Result<Workflow> {
    // `Context<String>`: this executor sends texts to the next one.
    let upper = Executor::function(
        "upper_case",
        |text: String, context: Context<String>| async move {
            context.send(text.to_uppercase());
            Ok(())
        },
    )?;
    // `Context<(), String>`: this one sends nothing, and its texts are outputs of the workflow.
    let reverse = Executor::function(
        "reverse_text",
        |text: String, context: Context<(), String>| async move {
            context.output(text.chars().rev().collect::<String>());
            Ok(())
        },
    )?;
    // `build` checks the types at each edge.
    WorkflowBuilder::new(&upper).edge(&upper, &reverse).build()
}

#[cfg(test)]
#[path = "../../tests/graph_workflow.rs"]
mod tests;
