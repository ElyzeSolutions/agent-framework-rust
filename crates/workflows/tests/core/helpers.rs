//! Executors and checks that many tests use.

use std::sync::Arc;

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{
    CheckpointStorage, Context, DataType, DeliveryStatus, Designation, EdgeGroup, EdgeRunner,
    Executor, FileCheckpointStorage, GraphProblem, RunState, RunnerContext, Workflow, WorkflowData,
    WorkflowEvent, WorkflowGraph, WorkflowMessage, WorkflowResult, WorkflowRun, WorkflowStream,
};
use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A message with any content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MockMessage {
    pub data: Value,
}

impl WorkflowData for MockMessage {
    fn data_type() -> DataType {
        DataType::named("mock_message")
    }
}

/// Makes a message.
pub fn mock(data: impl Into<Value>) -> MockMessage {
    MockMessage { data: data.into() }
}

/// Sends texts in capital letters.
pub fn text_executor(id: &str) -> Executor {
    let build = Executor::builder(id).kind("StringExecutor");
    build
        .on(|text: String, ctx: Context<String>| async move {
            ctx.send(text.to_uppercase());
            Ok(())
        })
        .build()
        .unwrap()
}

/// Joins the texts of a fan-in.
pub fn text_aggregator(id: &str) -> Executor {
    let build = Executor::builder(id).kind("StringAggregator");
    build
        .on(|texts: Vec<String>, ctx: Context<String>| async move {
            ctx.send(format!("Aggregated: {}", texts.join(", ")));
            Ok(())
        })
        .build()
        .unwrap()
}

/// Takes and sends numbers.
pub fn number_executor(id: &str) -> Executor {
    Executor::function(id, |number: i64, ctx: Context<i64>| async move {
        ctx.send(number * 2);
        Ok(())
    })
    .unwrap()
}

/// Takes and sends everything.
pub fn any_executor(id: &str) -> Executor {
    Executor::function(id, |value: Value, ctx: Context<Value>| async move {
        ctx.send(value);
        Ok(())
    })
    .unwrap()
}

/// Takes texts and says that it sends nothing.
pub fn silent_executor(id: &str) -> Executor {
    Executor::function(id, |_: String, _: Context| async { Ok(()) }).unwrap()
}

/// Takes texts and yields them.
pub fn output_executor(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<String, String>| async move {
        ctx.output(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// A graph without the builder.
pub fn graph(start: &str, executors: &[&Executor], groups: Vec<EdgeGroup>) -> WorkflowGraph {
    let executors = executors.iter().map(|one| (*one).clone()).collect();
    WorkflowGraph::new(start, executors, groups).unwrap()
}

/// Only these executors give outputs.
pub fn outputs(ids: &[&str]) -> Designation {
    Designation {
        outputs: Some(ids.iter().map(|id| (*id).to_owned()).collect()),
        ..Designation::default()
    }
}

/// The mistake of a graph, with its text.
pub fn problem(error: &Error) -> (GraphProblem, String) {
    let problem = error.detail::<GraphProblem>().unwrap().clone();
    (problem, error.message().to_owned())
}

/// The mistake of a workflow that cannot be built.
pub fn build_problem(result: Result<Workflow>) -> (GraphProblem, String) {
    problem(&result.unwrap_err())
}

/// The ids of executors, in order.
pub fn ids(executors: Vec<&Executor>) -> Vec<&str> {
    let mut ids: Vec<&str> = executors.into_iter().map(Executor::id).collect();
    ids.sort_unstable();
    ids
}

/// Reads a stream: all events, and the error at the end.
pub async fn read(stream: WorkflowStream) -> (Vec<WorkflowEvent>, Option<Error>) {
    let mut stream = stream;
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        match event {
            Ok(event) => events.push(event),
            Err(error) => return (events, Some(error)),
        }
    }
    (events, None)
}

/// The states in a list of events.
pub fn states(events: &[WorkflowEvent]) -> Vec<RunState> {
    let states = events.iter().filter_map(|event| match event {
        WorkflowEvent::Status { state } => Some(*state),
        _ => None,
    });
    states.collect()
}

/// The place of the first event with this name.
pub fn place(events: &[WorkflowEvent], name: &str) -> usize {
    let found = events.iter().position(|event| event.name() == name);
    found.unwrap_or_else(|| panic!("no event {name} in {events:?}"))
}

/// All events with this name.
pub fn named<'a>(events: &'a [WorkflowEvent], name: &str) -> Vec<&'a WorkflowEvent> {
    let events = events.iter();
    events.filter(|event| event.name() == name).collect()
}

/// Runs one executor with one message, without a workflow.
pub async fn execute(
    executor: &Executor,
    data: impl WorkflowData,
    context: &RunnerContext,
) -> Result<DeliveryStatus> {
    let group = EdgeGroup::single("START", executor.id(), None).unwrap();
    let graph = graph(executor.id(), &[executor], Vec::new());
    let message = WorkflowMessage::new(data.into_value(), "START");
    let runner = EdgeRunner::new(group, &graph).unwrap();
    runner.deliver(message, context).await
}

/// An empty folder that disappears at the end of the test.
pub struct TempFolder(pub std::path::PathBuf);

impl TempFolder {
    pub fn new() -> Self {
        let name = format!("workflows-{}", uuid::Uuid::new_v4());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A storage in this folder.
    pub fn storage(&self) -> Arc<FileCheckpointStorage> {
        Arc::new(FileCheckpointStorage::new(&self.0).unwrap())
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A test that hangs must fail.
pub async fn soon<F: Future>(work: F) -> F::Output {
    let limit = std::time::Duration::from_secs(20);
    tokio::time::timeout(limit, work).await.unwrap()
}

/// The same storage, as a workflow takes it.
pub fn shared<T: CheckpointStorage + 'static>(storage: &Arc<T>) -> Arc<dyn CheckpointStorage> {
    Arc::<T>::clone(storage)
}

/// Runs to the end and gives the result.
pub async fn done(run: WorkflowRun) -> WorkflowResult {
    soon(run.into_future()).await.unwrap()
}

/// Reads all events of a run that ends well.
pub async fn streamed(run: WorkflowRun) -> Vec<WorkflowEvent> {
    let (events, error) = soon(read(run.stream())).await;
    assert!(error.is_none(), "{error:?}");
    events
}
