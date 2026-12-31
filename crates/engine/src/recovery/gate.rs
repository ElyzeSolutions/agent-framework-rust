//! Holds saves back until somebody allowed the output.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};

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
/// save of this one model call waits for it, and not for the gate of the run.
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
    work: BoxFuture<'static, Result<()>>,
}

/// The messages of an answer that waits behind a [`SaveGate`]. All copies are the same answer, so a save finds what the check made
/// of it.
#[derive(Clone)]
pub struct HeldAnswer(Arc<Mutex<Answer>>);

struct Answer {
    messages: Vec<Message>,
    is_changed: bool,
    /// The answers of several runs together. Each of these runs has a save of its own.
    is_sum: bool,
}

impl HeldAnswer {
    /// An answer that nobody checked yet.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self::make(messages, false)
    }

    /// The final answer of several runs, for a loop. The answers of the runs wait behind the gate too.
    #[must_use]
    pub fn sum(messages: Vec<Message>) -> Self {
        Self::make(messages, true)
    }

    fn make(messages: Vec<Message>, is_sum: bool) -> Self {
        Self(Arc::new(Mutex::new(Answer {
            messages,
            is_changed: false,
            is_sum,
        })))
    }

    /// The messages as they are now.
    #[must_use]
    pub fn messages(&self) -> Vec<Message> {
        self.lock().messages.clone()
    }

    /// The messages that the check put in place of the first ones. `None`: the answer is as it was.
    #[must_use]
    pub fn changed(&self) -> Option<Vec<Message>> {
        let answer = self.lock();
        answer.is_changed.then(|| answer.messages.clone())
    }

    fn change(&self, messages: Vec<Message>) {
        let mut answer = self.lock();
        answer.messages = messages;
        answer.is_changed = true;
    }

    fn is(&self, messages: &[Message]) -> bool {
        self.lock().messages == messages
    }

    /// True when these messages have the answer in one piece.
    fn is_part_of(&self, messages: &[Message]) -> bool {
        let part = &self.lock().messages;
        !part.is_empty() && messages.windows(part.len()).any(|piece| piece == part)
    }

    fn lock(&self) -> MutexGuard<'_, Answer> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Without the messages: they wait because perhaps nobody may read them.
impl fmt::Debug for HeldAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let answer = self.lock();
        f.debug_struct("HeldAnswer")
            .field("messages", &answer.messages.len())
            .field("is_changed", &answer.is_changed)
            .finish()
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
        self.pass(Save {
            answer: None,
            work: Box::pin(save),
        })
        .await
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
        self.pass(Save {
            answer: Some(answer),
            work: Box::pin(save),
        })
        .await
    }

    /// Runs the save, or leaves it at the first closed gate on its way out.
    async fn pass(&self, save: Save) -> Result<()> {
        let mut gate = self.clone();
        loop {
            let outer = {
                let mut state = gate.lock();
                if state.holder.is_some() {
                    state.waiting.push_back(save);
                    return Ok(());
                }
                state.outer.clone()
            };
            match outer {
                Some(outer) => gate = outer,
                None => return save.work.await,
            }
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
            match &outer {
                Some(outer) => outer.pass(save).await?,
                None => save.work.await?,
            }
        }
        Ok(())
    }

    /// The same as [`release`](Self::release), after a check that changed the answer: each save of the answer that the check has
    /// `seen` writes the `allowed` messages. What was refused is never saved:
    ///
    /// - When the check saw the answers of several runs together, the last of these runs saves all allowed messages, and the ones before
    ///   it save no answer. Nobody knows which run an allowed message belongs to.
    /// - When no save has something of what the check saw, the last answer is the one.
    ///
    /// # Errors
    ///
    /// The same as for [`release`](Self::release).
    pub async fn release_changed(&mut self, seen: &[Message], allowed: Vec<Message>) -> Result<()> {
        self.open();
        let answers = self.saves.iter().filter_map(|save| save.answer.as_ref());
        let (sums, runs): (Vec<_>, Vec<_>) = answers.partition(|one| one.lock().is_sum);
        for answers in [sums, runs] {
            change_all(&answers, seen, &allowed);
        }
        self.release().await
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

/// Puts the allowed messages in place of the ones that the check has seen.
fn change_all(answers: &[&HeldAnswer], seen: &[Message], allowed: &[Message]) {
    let same: Vec<_> = answers.iter().filter(|one| one.is(seen)).collect();
    if !same.is_empty() {
        for answer in same {
            answer.change(allowed.to_vec());
        }
        return;
    }
    let parts: Vec<_> = answers.iter().filter(|one| one.is_part_of(seen)).collect();
    for part in &parts {
        part.change(Vec::new());
    }
    if let Some(last) = parts.last().copied().or(answers.last()) {
        last.change(allowed.to_vec());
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
