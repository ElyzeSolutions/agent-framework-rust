//! Gives the histories of an agent to the loop, for a run that saves after each model call.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use agent_framework_engine::{CallHistory, NamedMessages, SavedCall};

use crate::{Providers, SavedPart};

pub(super) struct Histories {
    providers: Providers,
    has_saved: AtomicBool,
}

impl Histories {
    pub(super) fn new(providers: Providers) -> Self {
        Self {
            providers,
            has_saved: AtomicBool::new(false),
        }
    }

    /// The run called the model, and the histories have that call.
    pub(super) fn has_saved(&self) -> bool {
        self.has_saved.load(Ordering::Acquire)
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
            let saved = self.providers.save_histories(session, part, &|| Ok(()));
            saved.await?;
            self.has_saved.store(true, Ordering::Release);
            Ok(())
        })
    }
}
