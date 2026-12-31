//! The conversations of a server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_core::types::Result;
use tokio::sync::{Mutex as Turn, OwnedMutexGuard};

use super::isolation::scoped;

/// Finds the session of a conversation.
#[derive(Default)]
pub(super) struct Sessions {
    pub store: Option<Arc<dyn SessionStore>>,
    /// The conversations in which a run works now. The next run waits: else the last one to save would delete the other one.
    turns: Mutex<HashMap<SessionKey, Weak<Turn<()>>>>,
}

/// The session of one run.
pub(super) struct Opened {
    pub session: Session,
    kept: Option<Kept>,
}

struct Kept {
    store: Arc<dyn SessionStore>,
    key: SessionKey,
    _turn: OwnedMutexGuard<()>,
}

impl Sessions {
    /// Opens the session of a conversation. Without a store each run gets an empty one with the id of the conversation, so a history
    /// outside of the agent finds its messages.
    pub(super) async fn open(
        &self,
        agent: &str,
        caller: Option<&str>,
        context_id: &str,
    ) -> Result<Opened> {
        let Some(store) = &self.store else {
            // Two callers can send the same id.
            let session = Session::with_id(scoped(context_id, caller));
            return Ok(Opened {
                session,
                kept: None,
            });
        };
        let mut key = SessionKey::new(context_id)?.with("agent", agent)?;
        if let Some(caller) = caller {
            key = key.with("caller", caller)?;
        }
        let turn = self.turn(&key).lock_owned().await;
        let session = store.load_or_new(&key).await?;
        let kept = Kept {
            store: Arc::clone(store),
            key,
            _turn: turn,
        };
        Ok(Opened {
            session,
            kept: Some(kept),
        })
    }

    fn turn(&self, key: &SessionKey) -> Arc<Turn<()>> {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turn) = turns.get(key).and_then(Weak::upgrade) {
            return turn;
        }
        // Only the conversations that work now stay here.
        turns.retain(|_, turn| turn.strong_count() > 0);
        let turn = Arc::default();
        turns.insert(key.clone(), Arc::downgrade(&turn));
        turn
    }
}

impl Opened {
    /// Saves the session, also after a run that failed: tools can have run.
    pub(super) async fn save(&self) -> Result<()> {
        let Some(kept) = &self.kept else {
            return Ok(());
        };
        kept.store.save(&kept.key, &self.session).await
    }
}
