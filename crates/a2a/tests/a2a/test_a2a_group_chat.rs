//! `packages/a2a/tests/test_a2a_group_chat.py`: agents on other machines in a team, and what happens when they ask something.

mod empty_turns;
mod questions;
mod storage;

use std::sync::Arc;

use agent_framework_a2a::A2AAgent;
use agent_framework_a2a::protocol::*;
use agent_framework_core::types::{Content, Result};
use agent_framework_orchestrations::{GroupChatBuilder, GroupChatState, Participant};
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::{RequestInfo, WorkflowResult, WorkflowRun};
use futures_util::StreamExt as _;

use crate::remote::*;

const TASK: &str = "task-input";
const CONTEXT: &str = "group-chat-context";
const PEER: &str = "session-backed";

/// The remote agent and then the peer, one time each.
const BOTH: &[&str] = &["remote", PEER];

async fn named(remote: &Remote, name: &str) -> Arc<A2AAgent> {
    Arc::new(remote.builder().name(name).build().await.unwrap())
}

/// An agent that counts its turns in its session, so it can also work without a new message.
fn session_backed() -> Arc<ScriptedAgent> {
    ScriptedAgent::new(PEER, |_, request| {
        let session = request.session.as_ref().unwrap();
        let turn = session.get::<u32>("turn").unwrap().unwrap_or(0) + 1;
        session.set("turn", turn);
        format!("Session turn {turn}")
    })
}

/// A chat in which the speakers have this order.
fn chat<P: Into<Participant>>(
    participants: impl IntoIterator<Item = P>,
    speakers: &'static [&'static str],
) -> GroupChatBuilder {
    GroupChatBuilder::new(participants)
        .select(
            move |chat: GroupChatState| async move { Ok(speakers[chat.current_round].to_owned()) },
        )
        .max_rounds(speakers.len())
}

/// The remote agent and its peer in one chat.
async fn with_peer(remote: &Remote, peer: &Arc<ScriptedAgent>) -> GroupChatBuilder {
    let remote = Participant::from(named(remote, "remote").await);
    chat([remote, peer.into()], BOTH)
}

/// Runs to the end. The reader takes the events of a stream, or only the result.
async fn try_run(run: WorkflowRun, stream: bool) -> Result<WorkflowResult> {
    in_time(async {
        if !stream {
            return run.await;
        }
        let mut events = run.stream();
        while let Some(event) = events.next().await {
            event?;
        }
        events.finish().await
    })
    .await
}

async fn run(run: WorkflowRun, stream: bool) -> WorkflowResult {
    try_run(run, stream).await.unwrap()
}

/// The only question of a run.
fn asked(result: &WorkflowResult) -> RequestInfo {
    let [request] = result.requests()[..] else {
        panic!("not one question: {:?}", result.requests());
    };
    request.clone()
}

/// The text of a question.
fn shown(request: &RequestInfo) -> String {
    let content = request.data.get::<Content>().unwrap();
    content.as_text().unwrap().to_owned()
}

/// The other agent asks with a text.
fn asks(text: &str) -> Task {
    doing(TASK, CONTEXT, TaskState::InputRequired, text)
}

/// The other agent asks without a text.
fn only_asks() -> Task {
    task(TASK, CONTEXT, TaskState::InputRequired)
}

/// The other agent ends its task.
fn ends(text: &str) -> Task {
    Task {
        context_id: CONTEXT.to_owned(),
        ..done(TASK, &[("answer", text)])
    }
}

/// The other agent got this answer for the task that asked.
fn check_answer(remote: &Remote, calls: usize, text: &str) {
    assert_eq!(remote.calls().len(), calls);
    let message = remote.message();
    assert_eq!(message.task_id.as_deref(), Some(TASK));
    assert_eq!(message.parts[0], Part::text(text));
}
