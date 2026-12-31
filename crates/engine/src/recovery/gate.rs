//! Holds saves back until somebody allowed the output.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};

use super::answer::{HeldAnswer, change_all};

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
///
/// Agent middleware puts the gate into the values of its request. Chat middleware can put one into the metadata of its call: then the
/// saves of this one model call wait for it, and not for the gate of the run. With [`HeldSaves::release_call`] the last answer of a run
/// waits for both.
#[derive(Clone, Default)]
pub struct SaveGate(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// The number of the last [`HeldSaves`].
    last: u64,
    /// The one that holds the gate closed.
    holder: Option<u64>,
    waiting: Saves,
    /// The gate of a check around this one.
    outer: Option<SaveGate>,
}

/// Saves in their order.
type Saves = VecDeque<Save>;

struct Save {
    /// The answer that it saves.
    answer: Option<HeldAnswer>,
    /// The gate of the run, for an answer that ends it. It comes after the gates around the model call.
    end: Option<SaveGate>,
    /// It waits at the gate of its run, because the run ends with it.
    is_end: bool,
    work: BoxFuture<'static, Result<()>>,
}

impl Save {
    fn new(
        answer: Option<HeldAnswer>,
        work: impl Future<Output = Result<()>> + Send + 'static,
    ) -> Self {
        Self {
            answer,
            end: None,
            is_end: false,
            work: Box::pin(work),
        }
    }

    /// Runs the save, or leaves it at the first closed gate on its way out. The gate of its run is the last one.
    async fn go(mut self, mut next: Option<SaveGate>) -> Result<()> {
        self.is_end = false;
        while let Some(gate) = next {
            let mut state = gate.lock();
            if state.holder.is_some() {
                state.waiting.push_back(self);
                return Ok(());
            }
            let outer = state.outer.clone();
            next = outer;
        }
        let Some(run) = self.end.take() else {
            return self.work.await;
        };
        self.is_end = true;
        let mut state = run.lock();
        // When nobody holds the gate, the check of the run is over, and it did not see this answer. So it is forgotten.
        if state.holder.is_some() {
            state.waiting.push_back(self);
        }
        Ok(())
    }
}

impl SaveGate {
    /// An open gate: each save works at once.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An open gate inside of another one: what it lets pass still waits for the outer check. For a check that finds the gate of
    /// another check in its request.
    #[must_use]
    pub fn inside(outer: Self) -> Self {
        let state = State {
            outer: Some(outer),
            ..State::default()
        };
        Self(Arc::new(Mutex::new(state)))
    }

    /// Closes the gate until the answer is released or dropped.
    ///
    /// # Errors
    ///
    /// The gate is closed already. Two checks would decide about the same saves.
    pub fn hold(&self) -> Result<HeldSaves> {
        let mut state = self.lock();
        if state.holder.is_some() {
            let text = "This run-persistence gate is already active; gates are not re-entrant.";
            return Err(Error::new(ErrorKind::Middleware, text));
        }
        state.last += 1;
        state.holder = Some(state.last);
        Ok(HeldSaves {
            gate: self.clone(),
            number: state.last,
            saves: Saves::new(),
        })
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
        Save::new(None, save).go(Some(self.clone())).await
    }

    /// The same as [`save`](Self::save), for a save that writes this answer. It must read the messages from `answer` when it runs,
    /// because the check can change them.
    ///
    /// # Errors
    ///
    /// The save failed. A save that waits gives its error to [`HeldSaves::release`].
    pub async fn save_answer(
        &self,
        answer: HeldAnswer,
        save: impl Future<Output = Result<()>> + Send + 'static,
    ) -> Result<()> {
        Save::new(Some(answer), save).go(Some(self.clone())).await
    }

    /// Tells the gate that the run goes on, or that another run with this gate starts. The answer that waited as the end of the run
    /// was not the end, so it is saved like the ones before it: the next model call needs it.
    ///
    /// # Errors
    ///
    /// A save failed. The ones after it still wait.
    pub async fn release_ends(&self) -> Result<()> {
        loop {
            let (save, outer) = {
                let mut state = self.lock();
                let place = state.waiting.iter().position(|save| save.is_end);
                let save = place.and_then(|place| state.waiting.remove(place));
                let Some(save) = save else { return Ok(()) };
                (save, state.outer.clone())
            };
            save.go(outer).await?;
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for SaveGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        f.debug_struct("SaveGate")
            .field("is_closed", &state.holder.is_some())
            .field("waiting", &state.waiting.len())
            .finish()
    }
}

/// The saves behind a closed [`SaveGate`]. When it is dropped without [`release`](Self::release), they are forgotten: an output that
/// nobody allowed is never saved.
#[must_use = "the gate opens again when this value is dropped"]
pub struct HeldSaves {
    gate: SaveGate,
    number: u64,
    /// The saves that a release has started with and not finished.
    saves: Saves,
}

impl HeldSaves {
    /// Opens the gate and saves everything, in order. With a gate around this one, the saves wait there.
    ///
    /// # Errors
    ///
    /// A save failed. The ones after it still wait; a second call goes on with them.
    pub async fn release(&mut self) -> Result<()> {
        self.open();
        let outer = self.gate.lock().outer.clone();
        while let Some(save) = self.saves.pop_front() {
            save.go(outer.clone()).await?;
        }
        Ok(())
    }

    /// The same as [`release`](Self::release), for a check of one model call in a run that has a check too: an answer without calls for
    /// tools ends the run, so its save goes on to the gate of the `run` and waits there for the check of the output. Everything else is
    /// saved now, because the tools start after it.
    ///
    /// When the run goes on after such an answer, for example because a person wrote another message, the agent calls
    /// [`SaveGate::release_ends`].
    ///
    /// # Errors
    ///
    /// The same as for [`release`](Self::release).
    pub async fn release_call(&mut self, run: &SaveGate) -> Result<()> {
        self.open();
        let outer = self.gate.lock().outer.clone();
        // The gate around both comes after the one of the run.
        let is_shared = match (&outer, &run.lock().outer) {
            (Some(own), Some(other)) => Arc::ptr_eq(&own.0, &other.0),
            _ => false,
        };
        while let Some(mut save) = self.saves.pop_front() {
            let is_end = save.answer.as_ref().is_some_and(|one| !one.has_calls());
            let next = if is_end {
                save.end = Some(run.clone());
                outer.clone().filter(|_| !is_shared)
            } else {
                outer.clone()
            };
            save.go(next).await?;
        }
        Ok(())
    }

    /// The same as [`release`](Self::release), after [`change`](Self::change).
    ///
    /// # Errors
    ///
    /// The same as for [`release`](Self::release).
    pub async fn release_changed(&mut self, seen: &[Message], allowed: Vec<Message>) -> Result<()> {
        self.change(seen, &allowed);
        self.release().await
    }

    /// Opens the gate after a check that changed the answer: each save of the answer that the check has `seen` will write the `allowed`
    /// messages. What was refused is never saved:
    ///
    /// - A save of the whole answer has all allowed messages. A save of a part of it has nothing then.
    /// - When the check saw the answers of several runs together, the last of these runs saves all allowed messages, and the ones before
    ///   it save no answer. Nobody knows which run an allowed message belongs to.
    /// - A save of one model call has only its own messages. When the check gives as many messages as it saw, with the same roles, each
    ///   call has the ones at its place. Else the last call has the new ones behind the last result.
    /// - When no save has something of what the check saw, the last answer is the one.
    pub fn change(&mut self, seen: &[Message], allowed: &[Message]) {
        self.open();
        let answers = self.saves.iter().filter_map(|save| save.answer.as_ref());
        change_all(&answers.collect::<Vec<_>>(), seen, allowed);
    }

    /// Opens the gate, and takes its saves. When another value holds the gate already, nothing changes: its saves are not allowed.
    fn open(&mut self) {
        let mut state = self.gate.lock();
        if state.holder == Some(self.number) {
            state.holder = None;
            self.saves.append(&mut state.waiting);
        }
    }
}

impl fmt::Debug for HeldSaves {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldSaves")
            .field("gate", &self.gate)
            .field("left", &self.saves.len())
            .finish_non_exhaustive()
    }
}

impl Drop for HeldSaves {
    fn drop(&mut self) {
        // The lock is free again when the saves are dropped: they can use the gate.
        self.open();
    }
}
