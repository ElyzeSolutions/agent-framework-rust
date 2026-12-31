//! Calls that can write into the same folder take turns.

use std::sync::{Arc, Weak};
use std::time::Duration;

use agent_framework_core::Values;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;

use super::MontyError;

/// Gives turns in the order of the questions. Written files are found by a look before and after a run, so two runs at the same time would
/// each get the files of both.
///
/// A call that a tool makes while its own call has the turn belongs to this turn, for example an agent that uses the same provider. Else
/// both would wait for each other. The turn ends when the call and all calls inside of it are done.
#[derive(Debug)]
pub struct Turns {
    free: Arc<Semaphore>,
    wait: Duration,
}

impl Default for Turns {
    /// A call waits up to 10 minutes.
    fn default() -> Self {
        Self::new(Duration::from_secs(600))
    }
}

/// A turn. It lasts until all copies are gone.
#[derive(Debug, Clone)]
#[must_use = "the drop gives the place back"]
pub struct Turn(Arc<OwnedSemaphorePermit>);

/// The turns of the calls around this one. It is a value of the run, so it also reaches an agent inside of a tool.
#[derive(Clone, Default)]
struct Held(Vec<Weak<OwnedSemaphorePermit>>);

impl Turns {
    /// A call waits up to `wait` for its turn.
    #[must_use]
    pub fn new(wait: Duration) -> Self {
        Self {
            free: Arc::new(Semaphore::new(1)),
            wait,
        }
    }

    /// Waits for a turn, or joins the one of the call around this one. `values` are the ones of the run.
    ///
    /// # Errors
    ///
    /// The turn did not come in time.
    pub async fn wait(&self, values: &Values) -> Result<Turn, MontyError> {
        let held = values.get::<Held>().map_or(&[][..], |held| &held.0);
        let mut held = held.iter().rev().filter_map(Weak::upgrade);
        if let Some(turn) = held.find(|turn| Arc::ptr_eq(turn.semaphore(), &self.free)) {
            return Ok(Turn(turn));
        }
        // A free turn is taken without a timer.
        if let Ok(permit) = Arc::clone(&self.free).try_acquire_owned() {
            return Ok(Turn(Arc::new(permit)));
        }
        match timeout(self.wait, Arc::clone(&self.free).acquire_owned()).await {
            Ok(Ok(permit)) => Ok(Turn(Arc::new(permit))),
            // Nobody closes the semaphore.
            Ok(Err(_)) | Err(_) => Err(MontyError::Busy(self.wait)),
        }
    }
}

impl Turn {
    /// Tells all calls inside of this one about the turn.
    pub fn enter(&self, values: &mut Values) {
        let mut held = values.get::<Held>().cloned().unwrap_or_default();
        held.0.retain(|turn| turn.strong_count() > 0);
        held.0.push(Arc::downgrade(&self.0));
        values.typed_mut().insert(held);
    }
}
