//! A provider that writes down what it sees, for the tests of filters.

use std::sync::{Arc, Mutex};

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    BoxFuture, ContextProvider, FinishedTurn, HistoryStore as _, Session, Turn,
};

/// What a provider saw.
#[derive(Debug, Clone, Default)]
pub struct Notes(Arc<Mutex<Seen>>);

#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The input before the run.
    pub before: Vec<String>,
    /// The input after the run.
    pub input: Vec<String>,
    /// The answer after the run.
    pub answer: Vec<String>,
}

impl Notes {
    pub fn seen(&self) -> Seen {
        self.0.lock().unwrap().clone()
    }
}

/// The provider. It adds nothing.
pub struct Noted(pub Notes);

impl ContextProvider for Noted {
    fn id(&self) -> &'static str {
        "noted"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.0.0.lock().unwrap().before = texts(&turn.input);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let mut seen = self.0.0.lock().unwrap();
        seen.input = texts(&turn.input);
        seen.answer = texts(&turn.answer.messages);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A provider that adds one message.
pub struct Fact(pub &'static str);

impl ContextProvider for Fact {
    fn id(&self) -> &'static str {
        "fact"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_messages("fact", [Message::user(self.0)]);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The messages of the history and of other providers, then the input.
pub fn everything(turn: &Turn) -> Vec<Message> {
    let context = turn.context().iter().flat_map(|(_, messages)| messages);
    context.chain(&turn.input).cloned().collect()
}

/// The texts that the usual history has in this session.
pub async fn stored(session: &Session) -> Vec<String> {
    texts(&SessionHistory::new().load(session).await.unwrap())
}

pub fn texts<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<String> {
    messages.into_iter().map(Message::text).collect()
}
