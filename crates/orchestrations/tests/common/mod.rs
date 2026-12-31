//! Runs of workflows for all tests of this crate.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate};
use agent_framework_testkit::{ScriptedAgent, in_time};
use agent_framework_workflows::{DataValue, WorkflowEvent, WorkflowResult, WorkflowRun};
use futures_util::StreamExt as _;

/// An agent that says its name.
pub fn echo(name: &str) -> Arc<ScriptedAgent> {
    ScriptedAgent::saying(name, format!("{name} reply"))
}

/// Runs to the end.
pub async fn done(run: WorkflowRun) -> WorkflowResult {
    in_time(run).await.unwrap()
}

/// Reads all events of a run that ends well.
pub async fn streamed(run: WorkflowRun) -> Vec<WorkflowEvent> {
    let mut stream = run.stream();
    let read = async move {
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.unwrap());
        }
        events
    };
    in_time(read).await
}

/// The text of an answer, of a part of an answer or of a plain text.
pub fn text(data: &DataValue) -> String {
    if let Some(answer) = data.get::<AgentResponse>() {
        return answer.text();
    }
    if let Some(update) = data.get::<AgentResponseUpdate>() {
        return update.text();
    }
    data.get::<String>().unwrap_or_else(|| format!("{data:?}"))
}

/// Who gives which output of the workflow.
pub fn outputs(events: &[WorkflowEvent]) -> Vec<(String, String)> {
    let outputs = events.iter().filter_map(|event| match event {
        WorkflowEvent::Output { executor_id, data } => Some((executor_id.to_string(), text(data))),
        _ => None,
    });
    outputs.collect()
}

/// Pairs for a comparison.
pub fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let expected = expected.iter();
    expected
        .map(|(one, two)| ((*one).to_owned(), (*two).to_owned()))
        .collect()
}
