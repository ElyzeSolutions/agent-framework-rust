//! Work in the background, with a limit.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use tokio::runtime::Handle;
use tokio::sync::{Semaphore, watch};
use tracing::{Instrument as _, warn};

use crate::PurviewFailure;

/// The longest time for one piece of work. Without it, a credential that never answers would keep a place for ever.
const TIME_LIMIT: Duration = Duration::from_mins(2);

/// Runs work that nobody waits for. The work goes on when this value is dropped.
pub(crate) struct Jobs {
    places: Arc<Semaphore>,
    /// The settings let at least one piece of work run. Without this, work would wait for ever.
    can_run: bool,
    /// How much work can be open: running and waiting.
    limit: usize,
    state: watch::Sender<State>,
}

#[derive(Default)]
struct State {
    open: usize,
    is_closed: bool,
}

impl Jobs {
    pub(crate) fn new(running: usize, waiting: usize) -> Self {
        let running = running.min(Semaphore::MAX_PERMITS);
        Self {
            places: Arc::new(Semaphore::new(running)),
            can_run: running > 0,
            limit: running.saturating_add(waiting),
            state: watch::Sender::default(),
        }
    }

    /// Starts work. It logs its own failures.
    pub(crate) fn start(&self, work: impl Future<Output = ()> + Send + 'static) -> Result<()> {
        if !self.can_run {
            let text = "No listeners for background jobs: the settings let none run.";
            return Err(PurviewFailure::Job.error(text));
        }
        let runtime = Handle::try_current().map_err(|error| {
            let text = "A background job needs a runtime of Tokio.";
            PurviewFailure::Job.error(text).with_source(error)
        })?;
        let running = Running::start(&self.state, self.limit)?;
        let places = Arc::clone(&self.places);
        let work = async move {
            // Nobody closes the semaphore.
            let _place = places.acquire_owned().await;
            if tokio::time::timeout(TIME_LIMIT, work).await.is_err() {
                warn!("a background job of Purview took too long");
            }
            drop(running);
        };
        runtime.spawn(work.in_current_span());
        Ok(())
    }

    /// Waits until no work is open.
    pub(crate) async fn finish(&self) {
        // The sender is `self`, so it is there.
        let _ = self
            .state
            .subscribe()
            .wait_for(|state| state.open == 0)
            .await;
    }

    /// Takes no more work.
    pub(crate) fn close(&self) {
        self.state.send_modify(|state| state.is_closed = true);
    }
}

/// Counts one piece of work until it is dropped, also when the work panics.
struct Running(watch::Sender<State>);

impl Running {
    fn start(state: &watch::Sender<State>, limit: usize) -> Result<Self> {
        let mut result = Ok(());
        state.send_modify(|state| {
            if state.is_closed {
                let text = "The background jobs are closed. Cannot queue job.";
                result = Err(PurviewFailure::Job.error(text));
            } else if state.open >= limit {
                let text = format!("Job queue is full. Current jobs: {}.", state.open);
                result = Err(PurviewFailure::JobLimit.error(text));
            } else {
                state.open += 1;
            }
        });
        result.map(|()| Self(state.clone()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0
            .send_modify(|state| state.open = state.open.saturating_sub(1));
    }
}
