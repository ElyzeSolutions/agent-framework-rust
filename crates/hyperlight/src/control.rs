//! The end of a run: its time is over, or its caller is gone.

use std::panic::resume_unwind;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::{HyperlightError, Interrupt, RunResult, Sandbox, SandboxError};

/// How long to wait until a run that could not be ended is asked again.
const AGAIN: Duration = Duration::from_millis(10);
/// How long the caller waits for a run that does not end. This computer can work for the code, and then nobody can stop the sandbox.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
struct State {
    deadline: Option<Instant>,
    is_stopped: bool,
    is_done: bool,
}

/// Belongs to one run. It needs no timer of an async runtime, so the time also ends when the runtime is gone.
#[derive(Debug)]
pub(super) struct Control {
    time: Duration,
    state: Mutex<State>,
    changed: Condvar,
}

impl Control {
    pub(super) fn new(time: Duration) -> Self {
        Self {
            time,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    /// Starts the time.
    pub(super) fn begin(&self) {
        // A time that this computer cannot count is no limit.
        self.state().deadline = Instant::now().checked_add(self.time);
    }

    /// The caller is gone.
    pub(super) fn stop(&self) {
        self.state().is_stopped = true;
        self.changed.notify_all();
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.state().is_stopped
    }

    /// The time that is left. `None` is no limit.
    pub(super) fn left(&self) -> Option<Duration> {
        let deadline = self.state().deadline?;
        Some(deadline.saturating_duration_since(Instant::now()))
    }

    /// An error when the run must end. For a caller that is gone, the kind of the error does not matter.
    pub(super) fn check(&self) -> Result<(), HyperlightError> {
        let is_over = self.left() == Some(Duration::ZERO);
        if is_over || self.is_stopped() {
            return Err(HyperlightError::Timeout);
        }
        Ok(())
    }

    /// Runs code and ends it when its time is over. `give_up` runs once when the code still does not end a moment later.
    pub(super) fn run(
        &self,
        sandbox: &mut dyn Sandbox,
        code: &str,
        give_up: &(dyn Fn() + Sync),
    ) -> Result<RunResult, SandboxError> {
        self.check().map_err(|_| SandboxError::Interrupted)?;
        let handle = sandbox.interrupt();
        let result = self.watched(Some(&*handle), give_up, || sandbox.run(code));
        // Code that ended a moment too late is too late.
        self.check().map_err(|_| SandboxError::Interrupted)?;
        result
    }

    /// Does work that nobody can end, for example the start of a sandbox. `give_up` runs once when it goes on too long after the time.
    pub(super) fn prepare<T>(
        &self,
        give_up: &(dyn Fn() + Sync),
        work: impl FnOnce() -> Result<T, SandboxError>,
    ) -> Result<T, SandboxError> {
        self.watched(None, give_up, work)
    }

    fn watched<T>(
        &self,
        handle: Option<&dyn Interrupt>,
        give_up: &(dyn Fn() + Sync),
        work: impl FnOnce() -> Result<T, SandboxError>,
    ) -> Result<T, SandboxError> {
        self.state().is_done = false;
        thread::scope(|scope| {
            // It tells the watcher also when the sandbox panics. Else the scope would wait for ever.
            let done = Done(self);
            let name = "hyperlight-watch".to_owned();
            let watcher = thread::Builder::new().name(name);
            let watcher = watcher.spawn_scoped(scope, || self.watch(handle, give_up));
            let watcher = watcher.map_err(|error| SandboxError::Failed(error.to_string()))?;
            let result = work();
            drop(done);
            // After this, nobody can end the next run by mistake.
            match watcher.join() {
                Ok(()) => result,
                Err(panic) => resume_unwind(panic),
            }
        })
    }

    fn watch(&self, handle: Option<&dyn Interrupt>, give_up: &dyn Fn()) {
        let mut asked: Option<Instant> = None;
        let mut has_given_up = false;
        let mut state = self.state();
        while !state.is_done {
            let left = state
                .deadline
                .map(|deadline| deadline.saturating_duration_since(Instant::now()));
            let pause = if state.is_stopped || left == Some(Duration::ZERO) {
                drop(state);
                if handle.is_some_and(Interrupt::kill) {
                    return;
                }
                let asked = asked.get_or_insert_with(Instant::now);
                if !has_given_up && asked.elapsed() >= PATIENCE {
                    has_given_up = true;
                    give_up();
                }
                state = self.state();
                Some(AGAIN)
            } else {
                left
            };
            if state.is_done {
                return;
            }
            state = match pause {
                Some(pause) => match self.changed.wait_timeout(state, pause) {
                    Ok((state, _)) => state,
                    Err(error) => error.into_inner().0,
                },
                None => (self.changed.wait(state)).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Done<'a>(&'a Control);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.state().is_done = true;
        self.0.changed.notify_all();
    }
}
