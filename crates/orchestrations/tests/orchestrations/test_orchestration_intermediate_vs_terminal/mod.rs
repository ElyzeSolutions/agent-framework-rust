//! `test_orchestration_intermediate_vs_terminal.py`

mod concurrent;
mod group_chat;
mod handoff;
mod magentic;
mod sequential;
mod validation;

use std::collections::BTreeSet;

use agent_framework_core::types::AgentResponse;
use agent_framework_core::{Agent as _, AgentExt as _};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{Workflow, WorkflowEvent};

use crate::common::{outputs, streamed};
use crate::helpers::progress;

/// The executors that give outputs, and the ones that show progress.
fn speakers(events: &[WorkflowEvent]) -> (Vec<String>, Vec<&str>) {
    let ends: BTreeSet<String> = outputs(events).into_iter().map(|one| one.0).collect();
    let progress: BTreeSet<&str> = progress(events).into_iter().collect();
    (ends.into_iter().collect(), progress.into_iter().collect())
}

async fn hello(workflow: &Workflow) -> Vec<WorkflowEvent> {
    streamed(workflow.run("hello".to_owned())).await
}

/// The parts of the answer of the workflow as an agent: their kind and text.
async fn as_agent(workflow: &Workflow) -> Vec<(String, String)> {
    let agent = workflow.as_agent().name("team").build().unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("team"));
    let answer: AgentResponse = in_time(agent.run("hi")).await.unwrap();
    let contents = answer.messages.iter().flat_map(|one| &one.contents);
    contents
        .map(|part| (part.type_name().to_owned(), part.to_string()))
        .collect()
}
