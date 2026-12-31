//! A workflow that waits for a person. The program can end in the meantime: a checkpoint in a file keeps the state.
//!
//! The first start writes a draft and ends. A start with an answer goes on: `cargo run -p examples --bin 15_question_to_person yes`.

use std::path::Path;
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient};
use agent_framework_workflows::{
    CheckpointStorage, FileCheckpointStorage, FunctionWorkflow, RunContext, Step,
};

const NAME: &str = "publish";

#[tokio::main]
async fn main() -> Result<()> {
    let folder = std::env::temp_dir().join("agent-framework-examples-checkpoints");
    let decision = std::env::args().nth(1);
    println!(
        "{}",
        publish(examples::chat_client()?, &folder, decision).await?
    );
    Ok(())
}

/// Without a decision: writes a draft and gives the question. With one: goes on from the checkpoint.
async fn publish(
    client: Arc<dyn ChatClient>,
    folder: &Path,
    decision: Option<String>,
) -> Result<String> {
    let storage: Arc<dyn CheckpointStorage> = Arc::new(FileCheckpointStorage::new(folder)?);
    let workflow = workflow(client, Arc::clone(&storage))?;
    let run = match (decision, storage.latest(NAME).await?) {
        (Some(decision), Some(paused)) => {
            let run = workflow.resume().checkpoint(paused.checkpoint_id);
            run.answer("review", decision)
        }
        _ => workflow.run("a bakery that opens at night".to_owned()),
    };
    let result = run.await?;
    let question = result
        .requests()
        .into_iter()
        .find_map(|request| request.data.get::<String>());
    Ok(question.unwrap_or_else(|| result.outputs::<String>().join("\n")))
}

fn workflow(
    client: Arc<dyn ChatClient>,
    storage: Arc<dyn CheckpointStorage>,
) -> Result<FunctionWorkflow> {
    let writer = ChatAgent::builder_with(client)
        .instructions("Write one sentence that announces the news.")
        .build()?;
    // A finished step keeps its result, so the model is not asked again after the answer of the person.
    let draft = Step::new("draft", move |topic: String, _: RunContext| {
        let writer = writer.clone();
        async move { Ok(writer.run(topic).await?.text()) }
    });
    let work = move |topic: String, run: RunContext| {
        let draft = draft.clone();
        async move {
            let text = run.step(&draft, topic).await?;
            let question = format!("Publish this text? (yes or no)\n{text}");
            let decision: String = run.ask_with_id("review", question).await?;
            Ok(match decision.as_str() {
                "yes" => format!("Published: {text}"),
                _ => "Not published.".to_owned(),
            })
        }
    };
    Ok(FunctionWorkflow::builder(NAME, work)
        .checkpoints(storage)
        .build())
}

#[cfg(test)]
#[path = "../../tests/question_to_person.rs"]
mod tests;
