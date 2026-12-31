//! What a program sees of a turn while it runs.
//!
//! - [`TurnListener`]: code in the worker gets each part of an answer.
//! - [`LiveChannel`]: other programs read the parts, can come back after a break, and can stop the turn.

mod channel;
mod memory;
mod raw;
mod sink;

pub use channel::{LiveChannel, LiveEvent, LiveKind, LivePage};
pub use memory::MemoryLive;

pub(crate) use raw::{answer_without_raw, update_without_raw};
pub(crate) use sink::LiveTurn;

use std::fmt;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Result};

/// Facts about a turn.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TurnInfo {
    /// The name of the agent.
    pub agent_name: String,
    /// The caller's name for the turn.
    pub correlation_id: String,
    /// The key of the conversation.
    pub session_id: String,
    /// The text of the request.
    pub request_message: String,
}

/// The text is private.
impl fmt::Debug for TurnInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnInfo")
            .field("agent_name", &self.agent_name)
            .field("correlation_id", &self.correlation_id)
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

/// Gets the parts of an answer while the agent writes it, for example to send them to a screen.
///
/// The turn waits for each call. An error only gives a line in the log: the answer in the state is the one that counts. What the
/// provider sent in its own form is not in the values.
pub trait TurnListener: Send + Sync {
    /// The agent starts. `attempt` is 1 for the first time. With a higher number, a worker stopped in the middle of the turn, and the
    /// updates from before can come again: a screen starts anew.
    fn started<'a>(&'a self, turn: &'a TurnInfo, attempt: u32) -> BoxFuture<'a, Result<()>> {
        let _ = (turn, attempt);
        Box::pin(std::future::ready(Ok(())))
    }

    /// A part of the answer.
    fn update<'a>(
        &'a self,
        update: &'a AgentResponseUpdate,
        turn: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        let _ = (update, turn);
        Box::pin(std::future::ready(Ok(())))
    }

    /// The whole answer. It is not saved yet.
    fn answer<'a>(
        &'a self,
        answer: &'a AgentResponse,
        turn: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        let _ = (answer, turn);
        Box::pin(std::future::ready(Ok(())))
    }
}
