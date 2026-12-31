//! What several tests need.

pub mod embedder;
pub mod logs;
pub mod store;

use agent_framework_core::{ContextProvider, Session, Turn};
use agent_framework_types::{AgentResponse, Message};

/// The start of a run in this session.
pub fn turn(session: &Session, input: impl IntoIterator<Item = Message>) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = input.into_iter().collect();
    turn
}

/// Tells the provider about a run that ended with success.
pub async fn finish(provider: &dyn ContextProvider, turn: Turn, answer: Vec<Message>) {
    let answer = AgentResponse {
        messages: answer,
        ..AgentResponse::default()
    };
    provider.after_run(&turn.finish(answer)).await.unwrap();
}

/// The texts that providers added to a run.
pub fn added(turn: &Turn) -> Vec<String> {
    let lists = turn.context().iter();
    lists
        .flat_map(|(_, messages)| messages.iter().map(Message::text))
        .collect()
}
