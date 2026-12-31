//! Holds saves back until somebody allowed the output.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};

/// Holds the saves of a run back until a check allowed its output. All copies are the same gate.
///
/// A middleware that checks the output of an agent closes the gate, runs the agent, and then releases or drops the saves:
///
/// ```
/// use agent_framework_engine::SaveGate;
///
/// # async fn example() -> agent_framework_core::types::Result<()> {
/// let gate = SaveGate::new();
/// let mut held = gate.hold()?;
/// // The run gets a copy of the gate and saves through it.
/// gate.save(async { Ok(()) }).await?;
/// let is_allowed = true;
/// if is_allowed {
///     held.release().await?;
/// }
/// // Without `release`, nothing is saved.
/// # Ok(())
/// # }
/// ```
///
/// Only a run that has the gate waits for it. A middleware that starts the run again gives each try the same gate, so all of them wait.
/// A tool never gets the gate of its run: an agent inside of a tool saves its own history at once.
#[derive(Clone, Default)]
pub struct SaveGate(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    is_closed: bool,
    waiting: VecDeque<BoxFuture<'static, Result<()>>>,
}

impl SaveGate {
    /// An open gate: each save works at once.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Closes the gate until the answer is released or dropped.
    ///
    /// # Errors
    ///
    /// The gate is closed already. Two checks would decide about the same saves.
    pub fn hold(&self) -> Result<HeldSaves> {
        let mut state = self.lock();
        if state.is_closed {
            let text = "This run-persistence gate is already active; gates are not re-entrant.";
            return Err(Error::new(ErrorKind::Middleware, text));
        }
        state.is_closed = true;
        Ok(HeldSaves(self.clone()))
    }

    /// Saves now, or later when the gate is closed.
    ///
    /// # Errors
    ///
    /// The save failed. A save that waits gives its error to [`HeldSaves::release`].
    pub async fn save(
        &self,
        save: impl Future<Output = Result<()>> + Send + 'static,
    ) -> Result<()> {
        {
            let mut state = self.lock();
            if state.is_closed {
                state.waiting.push_back(Box::pin(save));
                return Ok(());
            }
        }
        save.await
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for SaveGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        f.debug_struct("SaveGate")
            .field("is_closed", &state.is_closed)
            .field("waiting", &state.waiting.len())
            .finish()
    }
}

/// The saves behind a closed [`SaveGate`]. When it is dropped without [`release`](Self::release), they are forgotten: an output that
/// nobody allowed is never saved.
#[derive(Debug)]
#[must_use = "the gate opens again when this value is dropped"]
pub struct HeldSaves(SaveGate);

impl HeldSaves {
    /// Opens the gate and saves everything, in order.
    ///
    /// # Errors
    ///
    /// A save failed. The ones after it still wait; a second call goes on with them.
    pub async fn release(&mut self) -> Result<()> {
        self.0.lock().is_closed = false;
        loop {
            // The lock must not stay over the `await`.
            let next = self.0.lock().waiting.pop_front();
            match next {
                Some(save) => save.await?,
                None => return Ok(()),
            }
        }
    }
}

impl Drop for HeldSaves {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.is_closed = false;
        let forgotten = std::mem::take(&mut state.waiting);
        // The futures can use the gate when they are dropped.
        drop(state);
        drop(forgotten);
    }
}
