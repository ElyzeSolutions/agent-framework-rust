//! Parts that add context to a run and learn from its answer.

mod history;
mod stored;
mod turn;

use agent_framework_transcript::MessageList;
use agent_framework_types::{Error, Result};

pub use history::{
    Checkpoint, History, HistoryBudget, HistoryStore, LoadedHistory, MessageFilter, SaveContext,
    SkipHistories,
};
pub use stored::{StoredMessages, stored_json};
pub use turn::{FinishedTurn, Turn};

use crate::{BoxFuture, HostNote, Session, StateId};

/// Adds messages, instructions, tools and middleware to a run, and learns from its answer.
///
/// One provider serves many sessions at the same time. So it keeps no data of a session in itself: that goes into the state of the
/// session, under the id of the provider.
pub trait ContextProvider: Send + Sync {
    /// The key of its state, and the mark on its messages. It is unique in an agent.
    fn id(&self) -> &str;

    /// Runs before the first model call, in the order of the list. It sees what the providers before it added. An error stops the
    /// run.
    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let _ = turn;
        Box::pin(std::future::ready(Ok(())))
    }

    /// Runs when all providers added their messages, in the order of the list, and before any tool or model works.
    ///
    /// `messages` has everything that the first model call gets, also what a failed run left. A provider that must know all of it, for
    /// example to decide what a tool may do, looks here: `before_run` does not see the providers behind it. An error stops the run.
    ///
    /// # Errors
    ///
    /// The run must not start with these messages.
    fn context_ready(&self, turn: &mut Turn, messages: &MessageList) -> Result<()> {
        let _ = (turn, messages);
        Ok(())
    }

    /// Runs after a successful run, in the reverse order of the list.
    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let _ = turn;
        Box::pin(std::future::ready(Ok(())))
    }

    /// Runs after a run that failed or that somebody stopped, in the reverse order of the list. Nothing is saved then, and the caller can
    /// send the same input again. So this is for a note, or for the end of something that `before_run` opened.
    ///
    /// The answer in `turn` is empty. What the run had made is a detail of the error, see [`PartialRun`](crate::PartialRun). It does not
    /// run when a provider itself refused the run, when a reader drops the stream, and when the agent kept the answer of a stopped run:
    /// then `after_run` gets it. The caller gets the error after all providers are ready.
    fn run_failed<'a>(&'a self, turn: &'a FinishedTurn, error: &'a Error) -> BoxFuture<'a, ()> {
        let _ = (turn, error);
        Box::pin(std::future::ready(()))
    }

    /// Hears what a host did with a conversation outside of a run, see [`Agent::note`](crate::Agent::note). A provider that wraps another
    /// one passes it on.
    ///
    /// # Errors
    ///
    /// The state in the session does not allow it. The host must not store the conversation then.
    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        let _ = (session, note);
        Ok(())
    }

    /// `true`: when a loop runs the agent several times for one request of a person, `after_run` comes only at the end.
    fn once_per_turn(&self) -> bool {
        false
    }

    /// The history, when this provider is one. The agent loads and saves it itself.
    fn as_history(&self) -> Option<&History> {
        None
    }

    /// The memories of the agents that this provider can start, also behind the tools that it adds, see
    /// [`Agent::state_ids`](crate::Agent::state_ids).
    fn state_ids(&self) -> Vec<StateId> {
        Vec::new()
    }
}
