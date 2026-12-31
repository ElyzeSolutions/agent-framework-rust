//! Approvals: a person decides before a tool runs, and the host answers its own calls.
//!
//! The record in the session is the only authority. All answers of a caller are claims about it: a changed, repeated, foreign or
//! invented one runs nothing.
//!
//! | Module | Job |
//! | --- | --- |
//! | `state` | The form of the record |
//! | `store` | Writes what waits, before the caller sees it |
//! | `bind` | Compares one answer with the record |
//! | `mixed` | Puts answers into a batch that waits for a person and for the host |
//! | `decide` | Decides what a complete input allows, and takes it out of the record |
//! | `resolve` | The order of these steps before the first model call |
//! | `release` | Runs what is allowed |
//! | `stateless` | A conversation without a session: nothing runs |
//! | `correlate` | Which request, decision and result belong to which call |
//! | `rewrite` | The conversation as the model may see it |
//! | `budget` | The counters of a run that waits |
//! | `pending` | What a host may read about a session |

mod bind;
mod budget;
mod correlate;
mod decide;
mod mixed;
mod open_calls;
pub(crate) mod pending;
mod release;
mod resolve;
mod rewrite;
mod state;
mod stateless;
mod store;

use agent_framework_core::Session;

use crate::run::Run;
use crate::{RunEnd, RunSession};

pub(crate) use budget::saved_budget;
pub(crate) use state::CallRef;
pub(crate) use store::Held;

/// What the run does after its input is resolved.
pub(crate) enum Start {
    /// Asks the model.
    Go,
    /// Ends without a model call: something still waits, or a tool ended the run.
    End(RunEnd),
}

impl Run {
    /// The session that holds approvals. Only a session of the caller can: the caller must bring it back with the answer.
    pub(crate) fn approval_session(&self) -> Option<&Session> {
        match &self.setup.session {
            RunSession::Caller(session) => Some(session),
            _ => None,
        }
    }

    /// Before the first model call: requests that have an answer are nothing for the model, and open ones would be calls without
    /// a result.
    pub(crate) fn drop_answered_requests(&mut self) {
        rewrite::clean(&mut self.conversation);
    }
}
