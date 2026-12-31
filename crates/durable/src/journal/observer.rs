//! Writes the notes while a run works.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::{BoxFuture, RunEvent, RunObserver, Session, Verdict};

use super::TurnJournal;

/// Saves the session at each change, before each tool and after it. The run waits for it, so a tool never starts without a note about
/// it.
pub struct JournalObserver {
    journal: Arc<TurnJournal>,
    session: Session,
    /// The model gave an answer without calls.
    is_answered: AtomicBool,
    /// The observer of the program. It sees an event after the note about it.
    next: Option<Arc<dyn RunObserver>>,
}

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
            next,
        }
    }

    async fn note(&self, event: &RunEvent) -> Verdict {
        match event {
            RunEvent::ModelCallEnded { calls, .. } => {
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
        match self.journal.save(&self.session).await {
            Ok(()) => Verdict::Continue,
            Err(error) => Verdict::Stop(error),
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
