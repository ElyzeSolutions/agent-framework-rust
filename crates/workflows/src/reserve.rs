//! What a host does with a workflow that it makes for one request.

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::run::{Caller, Turn};
use crate::{RunState, Workflow, WorkflowCheckpoint};

fn refuse(text: &str) -> Result<()> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

impl Workflow {
    /// Takes the workflow, with all workflows inside of it, for one request of one person.
    ///
    /// An executor keeps values between its runs, for example the conversation of its agent. So two requests must never share one. The
    /// agents themselves keep nothing outside of their session, so several workflows can have the same agent.
    ///
    /// # Errors
    ///
    /// The workflow did run already, it has a storage of its own, or one of its executors was taken before.
    pub fn reserve(&self) -> Result<()> {
        self.check_fresh()?;
        if self.take_executors() {
            return Ok(());
        }
        refuse(
            "Native workflow requests cannot share workflows or executors. Use a request-aware factory that creates fresh instances.",
        )
    }

    fn check_fresh(&self) -> Result<()> {
        let is_fresh = {
            let progress = self.0.engine.progress();
            progress.status == RunState::Idle
                && !progress.running
                && progress.last_checkpoint.is_none()
        };
        if !is_fresh || !self.0.board.state.export().is_empty() {
            return refuse("Native hosting requires a freshly built, unrun workflow.");
        }
        if self.0.settings.storage.is_some() {
            return refuse(
                "Native hosting owns checkpoint storage; build the workflow without a store.",
            );
        }
        let executors = self.graph().executors().iter();
        let mut inner = executors.filter_map(|executor| executor.workflow());
        inner.try_for_each(Self::check_fresh)
    }

    fn take_executors(&self) -> bool {
        let mut executors = self.graph().executors().iter();
        executors.all(|one| one.reserve() && one.workflow().is_none_or(Self::take_executors))
    }

    /// Takes over everything that a checkpoint has, and runs nothing. The next run can then begin with a new message.
    ///
    /// To go on with the work of the checkpoint itself use [`WorkflowRun::checkpoint`](crate::WorkflowRun::checkpoint).
    ///
    /// # Errors
    ///
    /// The workflow runs now, or the checkpoint does not fit it. After a failure in the middle, build the workflow again.
    pub async fn restore(&self, checkpoint: WorkflowCheckpoint) -> Result<()> {
        let _turn = Turn::take(self, &Caller::Program)?;
        self.take_back(checkpoint).await?;
        self.0.engine.progress().status = if self.open_requests().is_empty() {
            RunState::Idle
        } else {
            RunState::IdleWithPendingRequests
        };
        Ok(())
    }
}
