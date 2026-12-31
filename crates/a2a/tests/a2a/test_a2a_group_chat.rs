//! `test_a2a_group_chat.py`

mod asks;
mod turns;

use std::sync::Arc;

use agent_framework_a2a::A2AAgent;
use agent_framework_a2a::protocol::{Message as RemoteMessage, PartContent, TaskState};
use agent_framework_core::Agent;
use agent_framework_core::types::Content;
use agent_framework_orchestrations::GroupChatBuilder;
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::{BoxError, RequestInfo, Workflow, WorkflowEvent, WorkflowRun};
use futures_util::StreamExt as _;

use crate::remote::{Item, Remote, doing, done, in_time, task};

const ASKS: TaskState = TaskState::InputRequired;
/// The context of all tasks of the other agent.
const CONTEXT: &str = "test-context";

/// The agent asks these questions, one in each turn, and then its task is done.
fn asking(task_id: &str, questions: &[&str]) -> Remote {
    let remote = Remote::default();
    for question in questions {
        let task = if question.is_empty() {
            task(task_id, CONTEXT, ASKS)
        } else {
            doing(task_id, CONTEXT, ASKS, question)
        };
        remote.answer(vec![task.into()]);
    }
    remote.answer(vec![finished(task_id)]);
    remote
}

fn finished(task_id: &str) -> Item {
    done(task_id, &[("answer", "Remote answer")]).into()
}

async fn agent(remote: &Remote, name: &str) -> A2AAgent {
    let agent = remote.builder().name(name).id(name);
    agent.build().await.unwrap()
}

/// An agent on this machine that can go on without a new message.
fn session_backed() -> Arc<ScriptedAgent> {
    ScriptedAgent::new("session-backed", |run, _| format!("Session turn {run}"))
}

/// The remote agent and these peers. The speakers come in this order.
async fn chat(
    remote: &Remote,
    peers: &[&Arc<ScriptedAgent>],
    speakers: &'static [&'static str],
) -> GroupChatBuilder {
    let mut all: Vec<Arc<dyn Agent>> = vec![Arc::new(agent(remote, "remote").await)];
    for peer in peers {
        all.push(Arc::<ScriptedAgent>::clone(peer));
    }
    let builder = GroupChatBuilder::new(all).max_rounds(speakers.len());
    builder.select(move |state| {
        let next = speakers[state.current_round].to_owned();
        std::future::ready(Ok::<_, BoxError>(next))
    })
}

/// The remote agent, and then the peer.
async fn pair(remote: &Remote, peer: &Arc<ScriptedAgent>) -> Workflow {
    let builder = chat(remote, &[peer], &["remote", "session-backed"]).await;
    builder.build().unwrap()
}

/// Runs to the end, and gives the open questions.
async fn questions(
    run: WorkflowRun,
    is_streamed: bool,
) -> agent_framework_core::types::Result<Vec<RequestInfo>> {
    if !is_streamed {
        return Ok(in_time(run)
            .await?
            .requests()
            .into_iter()
            .cloned()
            .collect());
    }
    let mut stream = run.stream();
    in_time(async {
        let mut requests = Vec::new();
        while let Some(event) = stream.next().await {
            if let WorkflowEvent::Request(request) = event? {
                requests.push(request);
            }
        }
        Ok(requests)
    })
    .await
}

/// The one open question of a run.
async fn question(run: WorkflowRun, is_streamed: bool) -> RequestInfo {
    let mut requests = questions(run, is_streamed).await.unwrap();
    assert_eq!(requests.len(), 1);
    requests.remove(0)
}

fn start(workflow: &Workflow) -> WorkflowRun {
    workflow.run("Start".to_owned())
}

fn reply(workflow: &Workflow, request: &RequestInfo, text: &str) -> WorkflowRun {
    let id = request.request_id.clone();
    workflow.resume().answer(id, Content::text(text))
}

fn asked(request: &RequestInfo) -> Content {
    request.data.get().unwrap()
}

/// The text of the first part of a message to the other agent.
fn text(message: &RemoteMessage) -> &str {
    match &message.parts[0].content {
        PartContent::Text(text) => text,
        other => panic!("not a text: {other:?}"),
    }
}
