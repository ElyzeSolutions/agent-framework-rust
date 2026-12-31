//! Messages that arrive while the run works.
//!
//! They come in at the top of a round, behind the results of the last batch. So each model call goes through the complete chain, and
//! no message stands between a call and its result.

use std::sync::Arc;

use agent_framework_core::RunEvent;
use agent_framework_core::transcript::Origin;
use agent_framework_core::types::Result;

use crate::run::Run;

impl Run {
    /// Moves the waiting messages into the run. The source hears of it before the model call that has them. A message that comes a
    /// second time is not taken again.
    pub(crate) async fn take_late_messages(&mut self) -> Result<bool> {
        let Some(source) = self.setup.late_messages.clone() else {
            return Ok(false);
        };
        let mut messages = source.receive().await?;
        messages.retain(|(id, _)| self.taken.insert(id.clone()));
        if messages.is_empty() {
            return Ok(false);
        }
        let ids: Vec<String> = messages.iter().map(|(id, _)| id.clone()).collect();
        source.acknowledge(&ids).await?;
        for (_, message) in messages {
            self.record_late(&message)?;
            let message = Arc::new(message);
            self.conversation.push(Arc::clone(&message), Origin::Run);
            self.made.push(message);
        }
        self.setup.observe(RunEvent::MessagesTaken { ids }).await?;
        Ok(true)
    }

    /// Ends the source, because the run has its answer. `true`: a message came in between, and the run must go on.
    ///
    /// The source decides in one step. So a message is either in this run, or the program knows that it still waits. After a limit
    /// the run cannot go on, and a waiting message stays with the source.
    pub(crate) async fn close_late_messages(&mut self, is_limited: bool) -> Result<bool> {
        let Some(source) = self.setup.late_messages.clone() else {
            return Ok(false);
        };
        let is_closed = source.close().await?;
        Ok(!is_closed && !is_limited)
    }
}
