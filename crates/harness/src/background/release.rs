//! Ends all tasks of a session.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Session;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, ErrorKind, Result};
use futures_util::future::join_all;

use super::BackgroundTasks;
use super::execution::{Execution, Outcome};
use super::runtime::Runtime;
use super::state::TaskState;

/// The place of the tasks: which provider, and which session.
pub(super) struct Release<'a> {
    pub(super) tasks: &'a BackgroundTasks,
    pub(super) provider: &'a Arc<str>,
    pub(super) session: &'a Session,
}

impl Release<'_> {
    /// Stops the running tasks and waits for their ends, at most for this time. Then it aborts them.
    pub(super) async fn stop(self, wait: Duration) -> Result<()> {
        let Some(runtime) = self.tasks.find(self.provider, self.session) else {
            return Ok(());
        };
        let Some(running) = close(&runtime) else {
            // Another caller does it. A caller that hears of the end can count on it.
            let mut released = runtime.released.subscribe();
            // The runtime is here, so its sender is too.
            let _ = released.wait_for(|is_released| *is_released).await;
            return Ok(());
        };
        // From here on the release reaches its end, also when somebody drops this future.
        let closing = Closing {
            place: Some(self),
            stopped: running.iter().map(|it| it.id().to_owned()).collect(),
            runtime,
        };
        for execution in &running {
            execution.stop();
        }
        let ends = join_all(running.iter().map(|execution| execution.ended()));
        if tokio::time::timeout(wait, ends).await.is_err() {
            let count = running.iter().filter(|it| it.is_running()).count();
            tracing::warn!(
                count,
                "background tasks did not stop in time, so they were aborted"
            );
        }
        drop(running);
        closing.finish()
    }

    /// Forgets the tasks when none of them runs.
    pub(super) fn when_idle(self) -> Result<()> {
        let Some(runtime) = self.tasks.find(self.provider, self.session) else {
            return Ok(());
        };
        {
            let mut tasks = runtime.lock();
            let count = tasks.running().count();
            if count > 0 {
                let id = self.session.id();
                let text = format!("Cannot release session {id}: {count} tasks still running.");
                return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
            }
            if tasks.is_closed {
                return Ok(());
            }
            tasks.is_closed = true;
        }
        let closing = Closing {
            place: Some(self),
            stopped: BTreeSet::new(),
            runtime,
        };
        closing.finish()
    }
}

/// Closes the place for new tasks. The answer has the running ones, or nothing when somebody else closed it.
fn close(runtime: &Runtime) -> Option<Vec<Arc<Execution>>> {
    let mut tasks = runtime.lock();
    if tasks.is_closed {
        return None;
    }
    tasks.is_closed = true;
    Some(tasks.running().cloned().collect())
}

/// A release that began. Its end comes also when its caller goes away.
struct Closing<'a> {
    place: Option<Release<'a>>,
    /// The runs that worked when the release began.
    stopped: BTreeSet<String>,
    runtime: Arc<Runtime>,
}

impl Closing<'_> {
    fn finish(mut self) -> Result<()> {
        self.end()
    }

    fn end(&mut self) -> Result<()> {
        let Some(place) = self.place.take() else {
            return Ok(());
        };
        let written = self.write(place.session, place.provider);
        // Somebody can still wait for a run, so it is not enough to forget it.
        let tracked = std::mem::take(&mut self.runtime.lock().tracked);
        for it in tracked.values() {
            it.execution.abort();
        }
        place
            .tasks
            .forget(place.provider, place.session, &self.runtime);
        self.runtime.released.send_replace(true);
        written
    }

    /// Tells the session how each task ended. A real answer stays. Tasks of others stay as they are, because a new place can have some.
    fn write(&self, session: &Session, key: &str) -> Result<()> {
        let tasks = self.runtime.lock();
        if tasks.tracked.is_empty() {
            return Ok(());
        }
        session.update(key, |state: &mut TaskState| {
            for info in &mut state.tasks {
                let Some(execution) = tasks.execution(info) else {
                    continue;
                };
                let outcome = execution.outcome();
                let is_cut = outcome.as_deref().is_none_or(|it| *it == Outcome::Canceled);
                if is_cut && self.stopped.contains(execution.id()) {
                    let text = "Task was canceled because the session was released.";
                    info.end(&Outcome::Failed(text.to_owned()));
                } else if let Some(outcome) = outcome {
                    info.end(&outcome);
                }
            }
        })
    }
}

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.end() {
            tracing::warn!(error = %log_text(&error), "the ends of background tasks did not reach their session");
        }
    }
}
