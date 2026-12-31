//! A store for sessions that writes down what it is asked for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session};

/// A clone is the same store.
#[derive(Clone, Default)]
pub struct Keeper {
    pub loaded: Arc<Mutex<Vec<SessionKey>>>,
    pub saved: Arc<Mutex<Vec<SessionKey>>>,
    sessions: Arc<MemorySessionStore>,
    is_full: Arc<AtomicBool>,
}

impl Keeper {
    /// A store that cannot save.
    pub fn full() -> Self {
        let keeper = Self::default();
        keeper.is_full.store(true, Ordering::SeqCst);
        keeper
    }

    /// Waits for the first save, and gives the number of all.
    pub async fn saves(&self) -> usize {
        let count = || self.saved.lock().unwrap().len();
        super::remote::in_time(async {
            while count() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await;
        count()
    }
}

impl SessionStore for Keeper {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        self.loaded.lock().unwrap().push(key.clone());
        self.sessions.load(key)
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        self.saved.lock().unwrap().push(key.clone());
        if self.is_full.load(Ordering::SeqCst) {
            return Box::pin(async { Err(Error::new(ErrorKind::Agent, "Session save failed")) });
        }
        self.sessions.save(key, session)
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        self.sessions.delete(key)
    }
}
