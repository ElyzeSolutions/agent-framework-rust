//! Notes that nobody needs any more.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::Result;
use serde_json::{Value, json};

use super::{PAUSE, Settings};
use crate::backend::EntitySignal;
use crate::invalid;
use crate::journal::{Journal, TurnKey};
use crate::state::SessionState;
use crate::worker::{EntityCall, EntityReply, Fault};

/// The operation that removes the notes of a deleted conversation. An entity sends it to itself.
pub(super) const FORGET: &str = "forget_notes";
/// The number of the conversation that a signal is about.
pub(super) const GENERATION: &str = "generation";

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

/// Where the notes of a conversation are. Each conversation of an address has its own place. The text of an entity begins with `@`, so
/// a number before it is clear.
pub(super) fn scope(entity: &str, generation: u64) -> String {
    match generation {
        0 => entity.to_owned(),
        number => format!("{number}{entity}"),
    }
}

/// The conversation that a signal is about.
pub(super) fn generation_of(call: &EntityCall) -> Result<u64> {
    let number = call.input.as_ref().and_then(|input| input.get(GENERATION));
    let number = number.and_then(Value::as_u64);
    number.ok_or_else(|| invalid("The signal does not say which conversation it is about."))
}

impl Settings {
    /// Remembers that the store can have notes about this turn.
    pub(super) fn has_notes(&self, key: &TurnKey) {
        self.notes.add(&key.session, &key.turn);
    }

    /// Removes the notes about the turns that are in the saved state. A note that stays does no harm: it goes away with its time.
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

    /// The signal that removes the notes of a deleted conversation.
    ///
    /// The scheduler takes the signal and the deletion in one step. Before that, the notes must stay: when the delivery gets lost, only
    /// they stop a second run of the tools.
    pub(super) fn forget_later(call: &EntityCall, generation: u64) -> EntitySignal {
        let input = json!({ GENERATION: generation });
        EntitySignal::new(call.entity.clone(), FORGET, Some(input))
    }

    /// Does what the signal of [`forget_later`](Self::forget_later) asks for. A new conversation has another place for its notes.
    pub(super) async fn forget_notes(&self, call: &EntityCall) -> Result<EntityReply, Fault> {
        let generation = generation_of(call)?;
        let Some(journal) = &self.journal else {
            return Ok(EntityReply::default());
        };
        if self.open(call)?.state.generation()? <= generation {
            // The conversation is not deleted, so its notes are in use.
            return Ok(EntityReply::default());
        }
        let session = scope(&call.entity.to_string(), generation);
        if let Err(error) = journal.forget_session(&session).await {
            tracing::warn!(kind = ?error.kind(), "the notes of a deleted conversation cannot be removed, so the signal comes again");
            let _is_ending = tokio::time::timeout(PAUSE, call.ending.stopped()).await;
            return Err(Fault::Redeliver);
        }
        self.notes.remove(&session);
        Ok(EntityReply::default())
    }
}
