//! What the tests of this crate share.

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_core::{ContextProvider, FinishedTurn, Session, Turn};
use agent_framework_mem0::{Mem0Client, Mem0Provider, Mem0Service};
use agent_framework_testkit::FakeTransport;

pub fn platform(service: &FakeTransport) -> Mem0Provider {
    Mem0Provider::new(Mem0Client::new(service.clone(), Mem0Service::Platform))
}

pub fn self_hosted(service: &FakeTransport) -> Mem0Provider {
    Mem0Provider::new(Mem0Client::new(service.clone(), Mem0Service::SelfHosted))
}

pub fn turn(session: &Session, input: Vec<Message>) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = input;
    turn
}

/// Runs `before_run` with these messages in a new session.
pub async fn before(provider: &Mem0Provider, input: Vec<Message>) -> Result<Turn> {
    let mut turn = turn(&Session::new(), input);
    provider.before_run(&mut turn).await?;
    Ok(turn)
}

/// Runs `after_run` with these messages in a new session.
pub async fn after(
    provider: &Mem0Provider,
    input: Vec<Message>,
    answer: Vec<Message>,
) -> Result<()> {
    provider.after_run(&finished(input, answer)).await
}

pub fn finished(input: Vec<Message>, answer: Vec<Message>) -> FinishedTurn {
    turn(&Session::new(), input).finish(AgentResponse::new(answer))
}

/// The texts that the provider added.
pub fn added(turn: &Turn, id: &str) -> Vec<String> {
    let own = turn.context().iter().filter(|(owner, _)| **owner == *id);
    own.flat_map(|(_, messages)| messages.iter().map(Message::text))
        .collect()
}
