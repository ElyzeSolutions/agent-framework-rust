//! The places where the session gets the record of a run. The recovery part fills them.

use agent_framework_core::types::{ChatResponse, Content, Message, Result};

use crate::HistoryOwner;
use crate::batch::{Ended, Executable};
use crate::run::{Run, Setup};

impl Setup {
    /// Directly after a tool ended, and before the observer hears of it. The open batch in the session gets the result.
    #[expect(
        clippy::unused_self,
        reason = "the recovery part needs the session here"
    )]
    pub(crate) fn keep_result(&self, _ended: &Ended) {}

    /// True when the session must have the results of each batch before the next model call.
    pub(crate) fn keeps_record(&self) -> bool {
        self.history == HistoryOwner::Program && self.session().is_some()
    }
}

impl Run {
    /// Before the first call of a batch starts. After a crash, the session says which calls had started.
    #[expect(
        clippy::unused_self,
        reason = "the recovery part needs the session here"
    )]
    #[expect(clippy::unnecessary_wraps, reason = "the recovery part can fail here")]
    pub(crate) fn open_batch(&self, _calls: &[(usize, Executable)]) -> Result<()> {
        Ok(())
    }

    /// After a batch, before the next model call and before the reader sees the results.
    #[expect(clippy::unnecessary_wraps, reason = "the recovery part can fail here")]
    pub(crate) fn record_batch(&mut self, response: &ChatResponse) -> Result<()> {
        if self.setup.keeps_record() {
            tracing::trace!(messages = response.messages.len(), "a batch is complete");
        }
        Ok(())
    }

    /// After a batch that stopped. Each call has a result.
    #[expect(
        clippy::unused_self,
        reason = "the recovery part needs the session here"
    )]
    pub(super) fn record_abort(&mut self, _messages: &[Message]) {}

    /// The service did not take these results. The next run must send them.
    #[expect(
        clippy::unused_self,
        reason = "the recovery part needs the session here"
    )]
    pub(super) fn record_unsent(&mut self, _input: &[Message], _results: &[Content]) {}

    /// A model call had all recorded results in its input.
    #[expect(
        clippy::unused_self,
        reason = "the recovery part needs the session here"
    )]
    pub(crate) fn clear_record(&mut self) {}
}
