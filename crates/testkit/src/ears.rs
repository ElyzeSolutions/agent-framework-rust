//! A context provider that hears how runs end.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Error, Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn};

/// A context provider that adds nothing and writes down how each run ended. All copies write the same list.
#[derive(Debug, Clone, Default)]
pub struct Ears(Arc<Mutex<Vec<String>>>);

impl Ears {
    /// One line for each run so far: its input, and `good` or the kind of the error.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn add(&self, turn: &FinishedTurn, end: &str) {
        let input: Vec<_> = turn.input.iter().map(Message::text).collect();
        let line = format!("{}: {end}", input.join("|"));
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
    }
}

impl ContextProvider for Ears {
    fn id(&self) -> &'static str {
        "ears"
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.add(turn, "good");
        Box::pin(std::future::ready(Ok(())))
    }

    fn run_failed<'a>(&'a self, turn: &'a FinishedTurn, error: &'a Error) -> BoxFuture<'a, ()> {
        self.add(turn, &format!("{:?}", error.kind()));
        Box::pin(std::future::ready(()))
    }
}
