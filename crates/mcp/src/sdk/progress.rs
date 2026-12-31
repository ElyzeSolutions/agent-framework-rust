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

#[cfg(test)]
mod tests {
    use agent_framework_core::Progress;
    use rmcp::model::NumberOrString;

    use super::*;

    /// A connection can live for months, so an ended call must leave nothing.
    #[test]
    fn an_ended_call_has_no_listener() {
        let listeners = Listeners::default();
        let token = |number| ProgressToken(NumberOrString::Number(number));
        let listen = |number| {
            let progress = CallProgress::new(Progress::default());
            listeners.listen(token(number), progress)
        };
        let first = listen(1);
        let second = listen(2);
        drop(first);
        assert!(!listeners.open().contains_key(&token(1)));
        assert!(listeners.open().contains_key(&token(2)));
        drop(second);
        assert!(listeners.open().is_empty());
    }
}
