//! Writes that go wrong.

use std::future::pending;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, HistoryStore, Session};

/// What happens to a write of a history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteTrouble {
    /// It does not come to its place, and the writer hears of it.
    NotWritten,
    /// It comes to its place, and the writer gets an error.
    LostAnswer,
    /// It comes to its place, and the writer hears nothing. The reader of the run leaves then.
    Silence,
}

impl WriteTrouble {
    /// Each kind.
    pub const ALL: [Self; 3] = [Self::NotWritten, Self::LostAnswer, Self::Silence];
}

#[derive(Default)]
struct Plan {
    trouble: Option<WriteTrouble>,
    /// So many writes go well before the trouble starts.
    left: usize,
    seen: usize,
}

/// The troubles of one place. The place asks before each write. All copies are the same plan.
#[derive(Clone, Default)]
pub struct WriteTroubles(Arc<Mutex<Plan>>);

impl WriteTroubles {
    /// What happens to the write that comes now. `None`: it goes well.
    #[must_use]
    pub fn next(&self) -> Option<WriteTrouble> {
        let mut plan = self.lock();
        plan.seen += 1;
        plan.trouble?;
        if plan.left > 0 {
            plan.left -= 1;
            return None;
        }
        plan.trouble
    }

    /// This write, counted from 1 and from now, and all later ones have the trouble.
    pub(super) fn start(&self, number: usize, trouble: WriteTrouble) {
        *self.lock() = Plan {
            trouble: Some(trouble),
            left: number.saturating_sub(1),
            seen: 0,
        };
    }

    /// So many writes came since the last start.
    pub(super) fn seen(&self) -> usize {
        self.lock().seen
    }

    pub(super) fn end(&self) {
        self.lock().trouble = None;
    }

    fn lock(&self) -> MutexGuard<'_, Plan> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A history with troubles, for a store that writes a save in one step.
pub struct TroubledHistory<S> {
    store: S,
    troubles: WriteTroubles,
}

impl<S> TroubledHistory<S> {
    /// This store with these troubles.
    pub fn new(store: S, troubles: &WriteTroubles) -> Self {
        let troubles = troubles.clone();
        Self { store, troubles }
    }
}

impl<S: HistoryStore> HistoryStore for TroubledHistory<S> {
    fn id(&self) -> &str {
        self.store.id()
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.store.load(session)
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let trouble = self.troubles.next();
            if trouble != Some(WriteTrouble::NotWritten) {
                self.store.save(session, messages).await?;
            }
            match trouble {
                None => Ok(()),
                Some(WriteTrouble::Silence) => pending().await,
                Some(_) => Err(Error::new(ErrorKind::Storage, "the disk is gone")),
            }
        })
    }
}
