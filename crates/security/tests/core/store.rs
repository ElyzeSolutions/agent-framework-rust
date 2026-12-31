//! A history that the test can read and change.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, HistoryStore, Session};

/// A store of somebody else. It can fail one time, and another writer can add messages.
#[derive(Clone, Default)]
pub struct Store {
    id: &'static str,
    /// How many times somebody asked for the messages.
    pub loads: Arc<AtomicUsize>,
    pub messages: Arc<Mutex<Vec<Message>>>,
    pub fails: Arc<Mutex<bool>>,
    /// It keeps nothing of the runs.
    is_fixed: bool,
}

impl Store {
    pub fn new(id: &'static str, messages: Vec<Message>) -> Self {
        Self {
            id,
            messages: Arc::new(Mutex::new(messages)),
            ..Self::default()
        }
    }

    pub fn fixed(id: &'static str, text: &str) -> Self {
        Self {
            is_fixed: true,
            ..Self::new(id, vec![Message::assistant(text)])
        }
    }

    pub fn change(&self, change: impl FnOnce(&mut Vec<Message>)) {
        change(&mut self.messages.lock().unwrap());
    }
}

impl HistoryStore for Store {
    fn id(&self) -> &str {
        self.id
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        let fails = std::mem::take(&mut *self.fails.lock().unwrap());
        let loaded = if fails {
            Err(Error::new(ErrorKind::Storage, "history load failed"))
        } else {
            Ok(self.messages.lock().unwrap().clone())
        };
        Box::pin(std::future::ready(loaded))
    }

    fn save<'a>(&'a self, _: &'a Session, new: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        if !self.is_fixed {
            self.change(|messages| messages.extend_from_slice(new));
        }
        Box::pin(std::future::ready(Ok(())))
    }
}
