//! What the server does itself, without the agent: it closes questions, and it answers a question about the state.

use std::collections::BTreeSet;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, RunRequest, StopToken, Tool};
use serde_json::json;

use super::context::run_values;
use super::decision::Answered;
use super::input::Input;
use super::notes::tell_added;
use super::session::RunSession;
use super::work::Work;
use super::{RequestFacts, confirm, record};
use crate::ids::new_id;
use crate::protocol::{Event, EventKind, RunInput};

/// Closes the questions in the workflow too. If not, it waits for ever for an answer that the person refused to give.
pub(super) async fn cancel_requests(
    work: &Work,
    answered: &Answered,
    input: &RunInput,
    context: &RequestFacts,
    state: &JsonMap,
    tools: &[Tool],
    stop: &StopToken,
) -> Result<()> {
    let agent = &work.agent.0;
    let Some(own) = agent.agent.own_state() else {
        return Ok(());
    };
    if answered.cancelled.is_empty() {
        return Ok(());
    }
    let run = RunRequest {
        options: ChatOptions {
            tools: tools.to_vec(),
            ..ChatOptions::default()
        },
        values: run_values(
            context.values.clone(),
            work.facts(input, state.clone()),
            work.has_thread_id,
        ),
        stop: stop.clone(),
        ..RunRequest::default()
    };
    own.cancel(cancelled(work, answered), run).await
}

/// The questions that the person closed, with the ids that the agent knows.
pub(super) fn cancelled(work: &Work, answered: &Answered) -> BTreeSet<String> {
    let ids = answered.cancelled.iter().map(|id| {
        let approval = work.agent.0.approvals.find(&work.thread, id);
        approval.map_or_else(|| id.clone(), |it| record::request_id(&it).to_owned())
    });
    ids.collect()
}

/// The person closed all questions. No agent works.
pub(super) async fn close_questions(work: &mut Work, session: &RunSession, answered: &Answered) {
    work.start().await;
    work.agent.0.approvals.remove_session(&work.thread);
    let over = if answered.over.is_empty() {
        &answered.cancelled
    } else {
        &answered.over
    };
    work.snapshots.clear_interrupts(Some(over)).await;
    if let Some(stored) = work.snapshots.stored() {
        let mut stored = stored.clone();
        stored.session_state = session.continuation();
        work.snapshots.save(stored).await;
    }
    work.finish(&[]).await;
}

/// The person answered a question about the state. The text is fixed, so the model is not needed.
pub(super) async fn confirm_change(
    work: &mut Work,
    session: &RunSession,
    answer: &JsonMap,
    read: Input,
    state: &JsonMap,
) -> Result<()> {
    tell_added(work, session, &read)?;
    let id = new_id();
    let text = confirm::reply(answer);
    let gone: BTreeSet<String> = confirm::question(&read.messages).into_iter().collect();
    let mut messages = read.before;
    let reply = json!({"id": id, "role": "assistant", "content": text});
    messages.extend(reply.as_object().cloned());
    let questions = work.snapshots.interrupts_without(&gone);
    work.start().await;
    work.save(session, messages, state, questions).await;
    let message_id = id;
    let events: [Event; 3] = [
        EventKind::TextMessageStart {
            message_id: message_id.clone(),
            role: "assistant".into(),
            name: None,
        }
        .into(),
        EventKind::TextMessageContent {
            message_id: message_id.clone(),
            delta: text,
        }
        .into(),
        EventKind::TextMessageEnd { message_id }.into(),
    ];
    work.send_all(events).await;
    work.finish(&[]).await;
    Ok(())
}
