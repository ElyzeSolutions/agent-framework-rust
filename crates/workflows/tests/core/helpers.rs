//! Executors and checks that many tests use.

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{
    Context, DataType, Designation, EdgeGroup, Executor, GraphProblem, Workflow, WorkflowData,
    WorkflowGraph,
};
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
