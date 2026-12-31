//! What the server tells the agent about the conversation that it keeps, see [`HostNote`].

use agent_framework_core::HostNote;
use agent_framework_core::types::{Message, Result};

use super::close::cancelled;
use super::decision::Answered;
use super::input::Input;
use super::session::RunSession;
use super::work::Work;

/// Tells which messages the server had stored itself, and which questions the person closed. Only the store decides it: a client
/// that says that a message is an old one changes nothing. The agent also hears what it does not get now but can get in a later run.
pub(super) fn tell_known(
    work: &Work,
    session: &RunSession,
    input: &Input,
    answered: &Answered,
) -> Result<()> {
    let (agent, session) = (&work.agent.0.agent, &session.session);
    let read = input.messages.iter().zip(&input.from_store);
    let stored = read.filter_map(|(message, &from_store)| from_store.then_some(message));
    let kept: Vec<&Message> = input.hidden.iter().chain(stored).collect();
    if !kept.is_empty() {
        agent.note(session, HostNote::Kept(&kept))?;
    }
    if !input.left_out.is_empty() {
        let left_out: Vec<&Message> = input.left_out.iter().collect();
        agent.note(session, HostNote::Added(&left_out))?;
    }
    let ids = cancelled(work, answered);
    if !ids.is_empty() {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        agent.note(session, HostNote::Closed(&ids))?;
    }
    Ok(())
}

/// Tells that the messages of the client are a part of the conversation now. The server says it before it stores them when no run has
/// read them yet. If not, the next request would take them for messages that the agent knows.
pub(super) fn tell_added(work: &Work, session: &RunSession, input: &Input) -> Result<()> {
    let all: Vec<&Message> = input.hidden.iter().chain(&input.messages).collect();
    let agent = &work.agent.0.agent;
    agent.note(&session.session, HostNote::Added(&all))
}
