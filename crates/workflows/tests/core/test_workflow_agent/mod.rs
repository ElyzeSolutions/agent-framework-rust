//! Python: `core/tests/workflow/test_workflow_agent.py`.

#![expect(
    clippy::module_inception,
    reason = "the Python class has the name of its file"
)]

mod test_workflow_agent;
mod test_workflow_agent_author_name;
mod test_workflow_agent_merge_updates;
mod test_workflow_agent_tool_approval;
mod test_workflow_as_agent_filtering_round8;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, FunctionResult, Message, UsageDetails,
};
use agent_framework_core::{Agent, AgentExt as _, IntoMessages, Session};
use agent_framework_workflows::{
    Context, Executor, Memory, Workflow, WorkflowAgent, WorkflowBuilder, WorkflowData,
};
use futures_util::StreamExt as _;
use serde_json::Value;

use crate::helpers::soon;

/// Takes messages and yields these values.
pub fn yielding<T: WorkflowData>(values: Vec<T>) -> Workflow {
    let handler = move |_: Vec<Message>, ctx: Context<(), T>| {
        let values = values.clone();
        async move {
            for value in values {
                ctx.output(value);
            }
            Ok(())
        }
    };
    let executor = Executor::function("yields", handler).unwrap();
    WorkflowBuilder::new(&executor).build().unwrap()
}

pub fn agent(workflow: &Workflow) -> WorkflowAgent {
    workflow.as_agent().name("Test Agent").build().unwrap()
}

/// Runs without a stream.
pub async fn whole(agent: &dyn Agent, input: impl IntoMessages) -> AgentResponse {
    soon(agent.run(input).into_future()).await.unwrap()
}

/// Runs with a stream and gives the updates and the answer.
pub async fn live(
    agent: &dyn Agent,
    input: impl IntoMessages,
) -> (Vec<AgentResponseUpdate>, AgentResponse) {
    soon(async {
        let mut stream = agent.run(input).stream();
        let mut updates = Vec::new();
        while let Some(update) = stream.next().await {
            updates.push(update.unwrap());
        }
        (updates, stream.finish().await.unwrap())
    })
    .await
}

/// Runs in a session, with a stream or without one.
async fn turn(
    agent: &WorkflowAgent,
    input: &str,
    session: &Session,
    is_live: bool,
) -> AgentResponse {
    let run = agent.run(input).session(session);
    let answer = async {
        if is_live {
            run.stream().finish().await
        } else {
            run.await
        }
    };
    soon(answer).await.unwrap()
}

pub fn update_texts(updates: &[AgentResponseUpdate]) -> Vec<String> {
    updates.iter().map(AgentResponseUpdate::text).collect()
}

pub fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

/// A message of the assistant with one text.
fn says(text: &str) -> Message {
    Message::assistant(text)
}

fn usage(input: i64, output: i64, total: i64) -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output)
        .with(UsageDetails::TOTAL, total)
}

/// The answer of the host to a call.
fn result(call_id: &str, value: impl Into<Value>) -> Message {
    let result = FunctionResult {
        call_id: call_id.to_owned(),
        result: Some(value.into()),
        ..FunctionResult::default()
    };
    Message::from(Content::from(result))
}

/// Yields and sends its own text and the first text that it gets.
fn simple(id: &str, text: &str, is_live: bool) -> Executor {
    let text = text.to_owned();
    let handler =
        move |messages: Vec<Message>,
              ctx: Context<Vec<Message>, (AgentResponse, AgentResponseUpdate)>| {
            let input = messages.first().map(Message::text);
            let text = format!("{text}: {}", input.unwrap_or_else(|| "no input".into()));
            async move {
                if is_live {
                    let id = Some(uuid::Uuid::new_v4().to_string());
                    ctx.output(AgentResponseUpdate {
                        message_id: id,
                        ..AgentResponseUpdate::text_part(&text)
                    });
                } else {
                    ctx.output(AgentResponse::from(says(&text)));
                }
                ctx.send(vec![says(&text)]);
                Ok(())
            }
        };
    Executor::function(id, handler).unwrap()
}

/// Two simple executors, one after the other.
fn two(first: (&str, &str), second: (&str, &str)) -> Workflow {
    let one = simple(first.0, first.1, false);
    let two = simple(second.0, second.1, false);
    let build = WorkflowBuilder::new(&one).edge(&one, &two);
    build.build().unwrap()
}

/// Remembers the messages that it gets.
fn capturing(seen: &Memory<Vec<Message>>, is_live: bool) -> Workflow {
    let seen = seen.clone();
    let handler = move |messages: Vec<Message>,
                        ctx: Context<(), (AgentResponse, AgentResponseUpdate)>| {
        let text = format!("Received {} messages", messages.len());
        seen.set(messages);
        async move {
            if is_live {
                ctx.output(AgentResponseUpdate::text_part(text));
            } else {
                ctx.output(AgentResponse::from(says(&text)));
            }
            Ok(())
        }
    };
    let executor = Executor::function("capturing", handler).unwrap();
    WorkflowBuilder::new(&executor).build().unwrap()
}
