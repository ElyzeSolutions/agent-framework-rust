//! Notes that nobody needs any more.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use super::Settings;
use crate::journal::{Journal, TurnKey};
use crate::state::SessionState;

/// More sessions than this are not kept here. Their notes go away with their time.
const MOST: usize = 10_000;

/// The turns that have notes. The notes can go only when the state has the turn, and a worker sees that at the next call.
#[derive(Clone, Default)]
pub(super) struct OpenNotes(Arc<Mutex<HashMap<String, Vec<String>>>>);

impl OpenNotes {
    fn add(&self, session: &str, turn: &str) {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if open.len() >= MOST && !open.contains_key(session) {
            open.clear();
        }
        let turns = open.entry(session.to_owned()).or_default();
        if !turns.iter().any(|known| known == turn) {
            turns.push(turn.to_owned());
        }
    }

    /// Takes the turns that the state has.
    fn take_saved(&self, session: &str, state: &SessionState) -> Vec<String> {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(turns) = open.get_mut(session) else {
            return Vec::new();
        };
        let is_saved = |turn: &String| state.outcome(turn).is_some();
        let (saved, rest): (Vec<_>, Vec<_>) = std::mem::take(turns).into_iter().partition(is_saved);
        if rest.is_empty() {
            open.remove(session);
        } else {
            *turns = rest;
        }
        saved
    }

    fn remove(&self, session: &str) {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.remove(session);
    }
}

impl fmt::Debug for OpenNotes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenNotes").finish_non_exhaustive()
    }
}

impl Settings {
    /// Remembers that the store can have notes about this turn.
    pub(super) fn has_notes(&self, key: &TurnKey) {
        self.notes.add(&key.session, &key.turn);
    }

    /// Removes the notes about the turns that are in the state. A note that stays does no harm: it goes away with its time.
    pub(super) async fn forget_saved(&self, session: &str, state: &SessionState) {
        let Some(journal) = &self.journal else {
            return;
        };
        for turn in self.notes.take_saved(session, state) {
            if let Err(error) = journal.forget(&TurnKey::new(session, turn)).await {
                tracing::warn!(kind = ?error.kind(), "the notes about a finished turn were not removed");
            }
        }
    }

    /// Removes the notes that nobody needs any more, once in a while and beside the turn. A turn whose request never comes again
    /// leaves some.
    pub(super) fn tidy_notes(&self) {
        let Some(journal) = self.journal.clone().filter(Journal::is_purge_due) else {
            return;
        };
        tokio::spawn(async move {
            if let Err(error) = journal.purge().await {
                tracing::warn!(kind = ?error.kind(), "old notes about durable turns were not removed");
            }
        });
    }

    /// Removes all notes of a conversation that is gone.
    pub(super) async fn forget_session(&self, session: &str) {
        self.notes.remove(session);
        if let Some(journal) = &self.journal
            && let Err(error) = journal.forget_session(session).await
        {
            tracing::warn!(kind = ?error.kind(), "the notes of a deleted conversation were not removed");
        }
    }
}
