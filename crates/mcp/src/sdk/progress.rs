//! Which call a notice about progress is for.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rmcp::model::{ProgressNotificationParam, ProgressToken};

use crate::progress::CallProgress;

/// The open calls of one connection that somebody listens to, by the token that the SDK gave them.
#[derive(Clone, Default)]
pub(super) struct Listeners(Arc<Mutex<HashMap<ProgressToken, CallProgress>>>);

/// The end of the call takes the listener away.
pub(super) struct Listening<'a> {
    listeners: &'a Listeners,
    token: ProgressToken,
}

impl Drop for Listening<'_> {
    fn drop(&mut self) {
        self.listeners.open().remove(&self.token);
    }
}

impl Listeners {
    fn open(&self) -> MutexGuard<'_, HashMap<ProgressToken, CallProgress>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn listen(&self, token: ProgressToken, progress: CallProgress) -> Listening<'_> {
        self.open().insert(token.clone(), progress);
        Listening {
            listeners: self,
            token,
        }
    }

    /// Gives a notice to its call. One with an unknown token, or for a call that ended, does nothing.
    pub(super) fn tell(&self, notice: &ProgressNotificationParam) {
        let progress = self.open().get(&notice.progress_token).cloned();
        if let Some(progress) = progress {
            progress.tell(notice.progress, notice.total, notice.message.as_deref());
        }
    }
}
