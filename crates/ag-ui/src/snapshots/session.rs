//! The stored conversation during one run.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::{SnapshotStore, ThreadKey, ThreadSnapshot};
use crate::emit::{messages_event, run_finished};
use crate::json::first_text;
use crate::messages::replace_old_media;
use crate::protocol::{Event, EventKind};

/// The only one who reads and writes the snapshot of a thread while a run works.
///
/// It reads one time, at the start. Without a store or without a scope it does nothing, and it has nothing.
pub struct ThreadSession {
    store: Option<(Arc<dyn SnapshotStore>, Arc<str>)>,
    thread_id: String,
    stored: Option<ThreadSnapshot>,
}

impl ThreadSession {
    /// Opens a thread, and reads its snapshot.
    ///
    /// # Errors
    ///
    /// The store cannot read, or the scope or the id of the thread is empty.
    pub async fn open(
        store: Option<Arc<dyn SnapshotStore>>,
        scope: Option<&str>,
        thread_id: &str,
    ) -> Result<Self> {
        let store = store.zip(scope.map(Arc::<str>::from));
        let mut stored = None;
        if let Some((store, scope)) = &store {
            stored = store
                .load(&ThreadKey::new(Arc::<str>::clone(scope), thread_id)?)
                .await?;
        }
        if let Some(stored) = &mut stored {
            let replaced = replace_old_media(&mut stored.messages);
            if replaced > 0 {
                // Safe in a log: `replaced` is a number.
                tracing::warn!(
                    "Replaced {replaced} unsupported media URI(s) in legacy AG-UI snapshot history."
                );
            }
        }
        Ok(Self {
            store,
            thread_id: thread_id.to_owned(),
            stored,
        })
    }

    /// Are there a store and a scope?
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.store.is_some()
    }

    /// The snapshot at the start of the run.
    #[must_use]
    pub const fn stored(&self) -> Option<&ThreadSnapshot> {
        self.stored.as_ref()
    }

    /// Writes to another thread from now on. The client gave no id, and the model service made one.
    pub fn set_thread(&mut self, thread_id: impl Into<String>) {
        self.thread_id = thread_id.into();
    }

    /// The stored conversation as a complete run. No agent works.
    ///
    /// # Errors
    ///
    /// A stored medium is broken.
    pub fn replay(&self, run_id: &str) -> Result<Vec<Event>> {
        let mut events = vec![run_started(run_id, &self.thread_id)];
        let mut interrupts = Vec::new();
        if let Some(stored) = &self.stored {
            if let Some(state) = &stored.state {
                let snapshot = Value::Object(state.clone());
                events.push(EventKind::StateSnapshot { snapshot }.into());
            }
            if !stored.messages.is_empty() {
                events.push(messages_event(stored.messages.clone())?);
            }
            interrupts = stored.interrupt.clone().unwrap_or_default();
        }
        events.push(run_finished(run_id, &self.thread_id, &interrupts));
        Ok(events)
    }

    /// The state for the run: the stored one, then the one of the request, then the defaults for what is missing.
    #[must_use]
    pub fn state(&self, request: Option<&JsonMap>, defaults: Option<&JsonMap>) -> JsonMap {
        let stored = self.stored.as_ref().and_then(|it| it.state.as_ref());
        let mut state = stored.cloned().unwrap_or_default();
        state.extend(request.into_iter().flatten().map(owned));
        for (key, value) in defaults.into_iter().flatten() {
            state.entry(key.as_str()).or_insert_with(|| value.clone());
        }
        state
    }

    /// The stored messages, and these after them. An answer to a question comes without the conversation.
    #[must_use]
    pub fn with_history(&self, messages: Vec<JsonMap>) -> Vec<JsonMap> {
        let Some(stored) = &self.stored else {
            return messages;
        };
        let mut all = stored.messages.clone();
        all.extend(messages);
        all
    }

    /// Keeps this snapshot. The events of the run are already on the screen, so an error of the store is only logged:
    /// the last snapshot stays.
    pub async fn save(&self, snapshot: ThreadSnapshot) {
        let Some((store, scope)) = &self.store else {
            return;
        };
        let saved = async {
            let key = ThreadKey::new(Arc::<str>::clone(scope), self.thread_id.as_str())?;
            store.save(&key, snapshot).await
        };
        if let Err(error) = saved.await {
            tracing::error!(error = %log_text(&error), "Failed to save AG-UI Thread Snapshot; keeping previous snapshot.");
        }
    }

    /// Removes questions that have an answer: those with these ids, or all.
    pub async fn clear_interrupts(&mut self, ids: Option<&BTreeSet<String>>) {
        if let Some(stored) = &mut self.stored {
            remove_interrupts(stored, ids);
        }
        let Some((store, scope)) = &self.store else {
            return;
        };
        let cleared = async {
            let key = ThreadKey::new(Arc::<str>::clone(scope), self.thread_id.as_str())?;
            // A run that saved since the start has newer messages.
            let Some(mut latest) = store.load(&key).await? else {
                return Ok(());
            };
            if latest.interrupt.is_none() {
                return Ok(());
            }
            remove_interrupts(&mut latest, ids);
            store.save(&key, latest).await
        };
        let cleared: Result<()> = cleared.await;
        if let Err(error) = cleared {
            tracing::error!(
                error = %log_text(&error),
                "Failed to clear AG-UI Thread Snapshot interrupt; keeping previous snapshot."
            );
        }
    }

    /// The stored questions without these.
    pub(crate) fn interrupts_without(&self, ids: &BTreeSet<String>) -> Vec<JsonMap> {
        let stored = self.stored.as_ref().and_then(|it| it.interrupt.as_deref());
        let is_open =
            |interrupt: &&JsonMap| !question_id(interrupt).is_some_and(|id| ids.contains(&id));
        stored
            .unwrap_or_default()
            .iter()
            .filter(is_open)
            .cloned()
            .collect()
    }
}

/// The id of a question.
pub(crate) fn question_id(interrupt: &JsonMap) -> Option<String> {
    first_text(interrupt, &["id", "interruptId"])
}

/// The start of a run.
pub(crate) fn run_started(run_id: &str, thread_id: &str) -> Event {
    EventKind::RunStarted {
        thread_id: thread_id.to_owned(),
        run_id: run_id.to_owned(),
        parent_run_id: None,
        input: None,
    }
    .into()
}

fn owned((key, value): (&String, &Value)) -> (String, Value) {
    (key.clone(), value.clone())
}

fn remove_interrupts(snapshot: &mut ThreadSnapshot, ids: Option<&BTreeSet<String>>) {
    let mut open = snapshot.interrupt.take().unwrap_or_default();
    match ids {
        Some(ids) => open.retain(|it| !question_id(it).is_some_and(|id| ids.contains(&id))),
        None => open.clear(),
    }
    snapshot.interrupt = Some(open).filter(|open| !open.is_empty());
}
