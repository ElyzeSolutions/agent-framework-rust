//! Writes the notes while a run works.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{BoxFuture, RunEvent, RunObserver, Session, Verdict};
use serde_json::Value;

use super::TurnJournal;

/// Saves the session at each change, before each tool and after it. The run waits for it, so a tool never starts without a note about
/// it.
pub struct JournalObserver {
    journal: Arc<TurnJournal>,
    session: Session,
    /// The model gave an answer without calls.
    is_answered: AtomicBool,
    /// A note was not saved.
    is_broken: AtomicBool,
    /// The observer of the program. It sees an event after the note about it.
    next: Option<Arc<dyn RunObserver>>,
    arrived: Option<ArrivedInputs>,
}

/// Gives the numbers of the input messages in the conversation with this id at the service.
pub(crate) type ArrivedInputs = Arc<dyn Fn(Option<&str>) -> BTreeSet<usize> + Send + Sync>;

impl JournalObserver {
    /// Writes the notes about a run on this session.
    #[must_use]
    pub fn new(
        journal: Arc<TurnJournal>,
        session: Session,
        next: Option<Arc<dyn RunObserver>>,
    ) -> Self {
        Self {
            journal,
            session,
            is_answered: AtomicBool::new(false),
            is_broken: AtomicBool::new(false),
            next,
            arrived: None,
        }
    }

    /// Also notes which input messages arrived.
    pub(crate) fn with_arrived(mut self, arrived: ArrivedInputs) -> Self {
        self.arrived = Some(arrived);
        self
    }

    /// True when the run stopped because a note was not saved. Such a run did not fail: another worker can go on with it. A note that can
    /// never be saved is a failure of the run instead, see [`JournalStore::write`](super::JournalStore::write).
    #[must_use]
    pub fn is_broken(&self) -> bool {
        self.is_broken.load(Ordering::Acquire)
    }

    async fn note(&self, event: &RunEvent) -> Verdict {
        match event {
            RunEvent::ModelCallEnded {
                is_answered: true,
                calls,
                ..
            } => {
                self.is_answered.store(calls.is_empty(), Ordering::Release);
                self.journal.input_arrived().await;
                return Verdict::Continue;
            }
            RunEvent::ModelCallStarted { .. } => {
                self.is_answered.store(false, Ordering::Release);
                return Verdict::Continue;
            }
            RunEvent::SessionChanged
            | RunEvent::ToolStarted { .. }
            | RunEvent::ToolEnded { .. } => {}
            _ => return Verdict::Continue,
        }
        // The session says now that the turn is over, and nobody has the answer yet. A worker that dies here would leave a session
        // that cannot give the answer again. The older note can, and `TurnJournal::finish` comes soon.
        if self.is_answered.load(Ordering::Acquire) {
            return Verdict::Continue;
        }
        let arrived = self.arrived.as_ref().map(|arrived| {
            let id = self.session.service_id();
            arrived(id.as_ref().and_then(Value::as_str))
        });
        match self.journal.save_with(&self.session, arrived).await {
            Ok(()) => Verdict::Continue,
            Err(error) => {
                // A note that no store takes stops each worker at the same place, so this one ends the turn.
                let is_final = error.kind() == ErrorKind::InvalidValue;
                self.is_broken.store(!is_final, Ordering::Release);
                Verdict::Stop(error)
            }
        }
    }
}

impl RunObserver for JournalObserver {
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        Box::pin(async move {
            if let Verdict::Stop(error) = self.note(event).await {
                return Verdict::Stop(error);
            }
            match &self.next {
                Some(next) => next.event(event).await,
                None => Verdict::Continue,
            }
        })
    }
}

impl fmt::Debug for JournalObserver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JournalObserver")
            .field("journal", &self.journal)
            .finish_non_exhaustive()
    }
}
