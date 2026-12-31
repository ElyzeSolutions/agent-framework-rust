//! A worker that runs.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::task::JoinHandle;

use super::Tasks;
use crate::backend::{MemoryHub, Scheduler};
use crate::sdk_gaps::{memory_worker, parallel_worker};

/// After the end of the grace, a step has this time to give itself back.
pub(super) const GIVE_BACK: Duration = Duration::from_secs(5);

/// The settings of a worker.
#[derive(Debug, Clone)]
pub struct Worker {
    /// How many orchestrations, steps and entities run at the same time, each. Each one that runs keeps a thread of the pool for
    /// blocking work, and the pool of tokio has 512. Default: 100.
    pub parallel: u32,
    /// The time for running steps when the worker stops. Default: 30 seconds.
    pub grace: Duration,
}

impl Default for Worker {
    fn default() -> Self {
        Self {
            parallel: 100,
            grace: Duration::from_secs(30),
        }
    }
}

impl Worker {
    /// Works for the scheduler until somebody stops it. A lost connection comes back alone.
    ///
    /// All workers of one hub must know the same entities: the emulator gives a turn to any of them, and a worker without the agent
    /// refuses it. Programs with different agents need a hub each.
    ///
    /// # Errors
    /// The settings or the names cannot be used.
    pub fn start(&self, scheduler: &Scheduler, tasks: Arc<Tasks>) -> Result<RunningWorker> {
        let signals = Signals::default();
        let run = parallel_worker::run(scheduler.client(), tasks, self.parallel, signals.clone())?;
        Ok(RunningWorker {
            task: Some(tokio::spawn(run)),
            signals,
            grace: self.grace,
        })
    }

    /// Works for a scheduler in memory. All workers of one hub must know the same entities.
    ///
    /// # Errors
    /// Zero parallel steps.
    pub fn start_in_memory(&self, hub: &MemoryHub, tasks: Arc<Tasks>) -> Result<RunningWorker> {
        let signals = Signals::default();
        let run = memory_worker::run(hub.clone(), tasks, self.parallel, signals.clone())?;
        Ok(RunningWorker {
            task: Some(tokio::spawn(run)),
            signals,
            grace: self.grace,
        })
    }
}

/// The three steps of an end.
#[derive(Debug, Clone, Default)]
pub(crate) struct Signals {
    /// No new work.
    pub(crate) closing: StopToken,
    /// Running steps give themselves back.
    pub(crate) ending: StopToken,
    /// Running steps are dropped where they are.
    pub(crate) killed: StopToken,
}

/// A worker that runs. Dropping it is like the end of the process: running steps are dropped, and the scheduler gives them out again.
#[must_use = "the worker stops when this value is dropped"]
pub struct RunningWorker {
    task: Option<JoinHandle<Result<()>>>,
    signals: Signals,
    grace: Duration,
}

impl RunningWorker {
    /// Takes no new work and waits for the running steps. A step that needs longer than the grace goes back to the scheduler.
    ///
    /// # Errors
    /// The worker had failed before.
    pub async fn stop(mut self) -> Result<()> {
        self.signals.closing.stop("the worker stops");
        let Some(mut task) = self.task.take() else {
            return Ok(());
        };
        let ends = [
            (self.grace, &self.signals.ending),
            (GIVE_BACK, &self.signals.killed),
        ];
        for (time, next) in ends {
            if let Ok(ended) = tokio::time::timeout(time, &mut task).await {
                return joined(ended);
            }
            next.stop("the time of the worker is over");
        }
        joined(task.await)
    }

    /// Waits until the worker ends alone. This happens only after an error that a new try cannot mend.
    ///
    /// # Errors
    /// The error of the worker.
    pub async fn wait(&mut self) -> Result<()> {
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let ended = task.await;
        self.task = None;
        joined(ended)
    }
}

fn joined(ended: std::result::Result<Result<()>, tokio::task::JoinError>) -> Result<()> {
    ended.unwrap_or_else(|_| Err(Error::new(ErrorKind::Other, "The worker panicked.")))
}

impl Drop for RunningWorker {
    fn drop(&mut self) {
        self.signals.closing.stop("the worker is gone");
        self.signals.killed.stop("the worker is gone");
    }
}

impl fmt::Debug for RunningWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunningWorker").finish_non_exhaustive()
    }
}
