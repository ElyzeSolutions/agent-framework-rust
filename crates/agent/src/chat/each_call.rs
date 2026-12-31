//! Gives the histories of an agent to the loop, for a run that saves after each model call.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, Session};
use agent_framework_engine::{CallHistory, NamedMessages, SavedCall};

use crate::history::call_ids;
use crate::{Providers, SavedPart};

pub(super) struct Histories {
    providers: Providers,
    has_saved: AtomicBool,
    /// The framework ids of the calls that the histories have from this run.
    calls: Mutex<HashSet<String>>,
}

impl Histories {
    pub(super) fn new(providers: Providers) -> Self {
        Self {
            providers,
            has_saved: AtomicBool::new(false),
            calls: Mutex::default(),
        }
    }

    /// The run called the model, and the histories have that call.
    pub(super) fn has_saved(&self) -> bool {
        self.has_saved.load(Ordering::Acquire)
    }

    /// The messages of the run that come behind its last saved call. The session keeps a call together with its result, so it can
    /// give a call that the histories have already.
    pub(super) fn unsaved<'a>(&self, messages: &'a [Message]) -> &'a [Message] {
        let calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let is_saved = |message: &Message| call_ids(message).any(|id| calls.contains(id));
        let last = messages.iter().rposition(is_saved);
        let behind = last.and_then(|last| messages.get(last + 1..));
        behind.unwrap_or(messages)
    }
}

impl CallHistory for Histories {
    fn is_empty(&self) -> bool {
        self.providers.histories().next().is_none()
    }

    fn read_ids(&self) -> Vec<Arc<str>> {
        let readable = self.providers.histories().filter(|history| history.load);
        readable.map(|history| history.store.id().into()).collect()
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<NamedMessages>>> {
        Box::pin(self.providers.load_histories(session))
    }

    fn save<'a>(&'a self, session: &'a Session, call: &'a SavedCall) -> BoxFuture<'a, Result<()>> {
        let part = SavedPart {
            context: &call.context,
            input: &call.input,
            answer: &call.response.messages,
        };
        Box::pin(async move {
            // The loop itself forgets the results that are saved.
            let left = call.is_left_out;
            let outside = left.then(|| self.providers.clone().without_session());
            let providers = outside.as_ref().unwrap_or(&self.providers);
            let saved = providers.save_histories(session, part, &|| Ok(()));
            saved.await?;
            let ids = call.response.messages.iter().flat_map(call_ids);
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            calls.extend(ids.map(str::to_owned));
            drop(calls);
            self.has_saved.store(true, Ordering::Release);
            Ok(())
        })
    }
}
