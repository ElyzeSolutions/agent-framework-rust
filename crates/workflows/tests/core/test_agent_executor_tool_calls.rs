//! Agents in a workflow whose calls need the outside: a person, the host, or a computer.

mod approvals;
mod as_agent;
mod computer;
mod computer_end;
mod host;
mod mixed_history;
mod resume;

use std::sync::Arc;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, FunctionCall, FunctionResult, Message};
use agent_framework_testkit::{FakeClient, tool};
use agent_framework_workflows::{
    AgentExecutorResponse, Context, Executor, RequestInfo, Workflow, WorkflowBuilder,
    WorkflowEvent, WorkflowResult, WorkflowRun,
};

use crate::agents::LoopAgent;
use crate::helpers::{done, streamed};

const DONE: &str = "Tool executed successfully.";

/// Runs in both ways and gives the events.
async fn events(run: WorkflowRun, is_streamed: bool) -> Vec<WorkflowEvent> {
    if is_streamed {
        streamed(run).await
    } else {
        done(run).await.events().to_vec()
    }
}

/// The open questions, with their contents.
fn questions(events: &[WorkflowEvent]) -> Vec<(RequestInfo, Content)> {
    let requests = events.iter().filter_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request.clone()),
        _ => None,
    });
    requests
        .map(|request| (request.clone(), request.data.get().unwrap()))
        .collect()
}

/// The texts in the outputs. The parts of a stream are joined.
fn texts(events: &[WorkflowEvent]) -> String {
    let values = events
        .iter()
        .filter_map(WorkflowEvent::output::<serde_json::Value>);
    values
        .map(|value| value.as_str().unwrap_or_default().to_owned())
        .collect()
}

/// A tool that a person must allow.
fn guarded() -> Tool {
    let run = |values: &agent_framework_core::types::JsonMap| {
        format!(
            "Executed tool with query: {}",
            values["query"].as_str().unwrap()
        )
    };
    tool("mock_tool_requiring_approval", &["query"], run).needs_approval()
}

fn call(id: &str, name: &str, query: &str) -> Content {
    FunctionCall::new(id, name, format!(r#"{{"query": "{query}"}}"#)).into()
}

/// Yields the text of the agent before it.
fn show_text() -> Executor {
    let handler = |response: AgentExecutorResponse, ctx: Context<(), String>| async move {
        ctx.output(response.agent_response.text());
        Ok(())
    };
    Executor::function("test_executor", handler).unwrap()
}

/// The agent, and an executor that yields its text.
fn with_text(agent: &Arc<LoopAgent>) -> Workflow {
    let show = show_text();
    let build = WorkflowBuilder::new(agent).edge(agent, &show);
    build.output_from([&show]).build().unwrap()
}

/// All parts of all messages that the model got in its last request.
fn last_request(client: &FakeClient) -> Vec<(Message, Content)> {
    let request = client.requests().pop().unwrap();
    let messages = request.messages.visible();
    messages
        .flat_map(|message| {
            let contents = message.contents.iter();
            contents.map(|content| (message.clone(), content.clone()))
        })
        .collect()
}

fn results(client: &FakeClient) -> Vec<FunctionResult> {
    let parts = last_request(client).into_iter();
    parts
        .filter_map(|(_, content)| content.as_function_result().cloned())
        .collect()
}

fn outputs(result: &WorkflowResult) -> Vec<String> {
    result.outputs()
}
