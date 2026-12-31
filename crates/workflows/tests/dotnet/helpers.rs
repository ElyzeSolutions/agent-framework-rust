//! Small executors and shortcuts for these tests.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{
    CheckpointStorage, Context, Executor, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
    WorkflowEvent, WorkflowResult, WorkflowRun,
};

/// Sends each text on.
pub fn forward(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// Shows each text as an output.
pub fn show(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// Asks with the text that it gets, and shows the text together with the answer. The id of the request is `asked`.
pub fn asking() -> Workflow {
    let build = Executor::builder("asks").on(|text: String, ctx: Context| async move {
        ctx.ask_with_id::<_, String>("asked", text);
        Ok(())
    });
    let build = build.on_answer(
        |question: String, answer: String, ctx: Context<(), String>| async move {
            ctx.output(format!("{question} {answer}"));
            Ok(())
        },
    );
    let start = build.build().unwrap();
    WorkflowBuilder::new(&start).name("asking").build().unwrap()
}

/// A storage in memory.
pub fn storage() -> Arc<dyn CheckpointStorage> {
    Arc::new(InMemoryCheckpointStorage::new())
}

/// The run has 20 seconds, so a test that hangs fails.
pub async fn tried(run: WorkflowRun) -> Result<WorkflowResult> {
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, run.into_future())
        .await
        .unwrap()
}

/// Runs to the end.
pub async fn done(run: WorkflowRun) -> WorkflowResult {
    tried(run).await.unwrap()
}

/// The error of a run that must fail.
pub async fn failed(run: WorkflowRun) -> Error {
    tried(run).await.unwrap_err()
}

/// The numbers of the rounds that a run did.
pub fn rounds(result: &WorkflowResult) -> Vec<usize> {
    let number = |event: &WorkflowEvent| match event {
        WorkflowEvent::SuperstepCompleted { iteration } => Some(*iteration),
        _ => None,
    };
    result.events().iter().filter_map(number).collect()
}
