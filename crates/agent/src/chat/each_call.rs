//! Gives the histories of an agent to the loop, for a run that saves after each model call.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use agent_framework_engine::{CallHistory, NamedMessages, SavedCall};

use crate::{Providers, SavedPart};

pub(super) struct Histories(pub(super) Providers);

impl CallHistory for Histories {
    fn is_empty(&self) -> bool {
        self.0.histories().next().is_none()
    }

    fn read_ids(&self) -> Vec<Arc<str>> {
        let readable = self.0.histories().filter(|history| history.load);
        readable.map(|history| history.store.id().into()).collect()
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<NamedMessages>>> {
        Box::pin(self.0.load_histories(session))
    }

    fn save<'a>(&'a self, session: &'a Session, call: &'a SavedCall) -> BoxFuture<'a, Result<()>> {
        let part = SavedPart {
            context: &call.context,
            input: &call.input,
            answer: &call.response.messages,
        };
        // The loop itself forgets the results that are saved.
        Box::pin(self.0.save_histories(session, part, &|| Ok(())))
    }
}
