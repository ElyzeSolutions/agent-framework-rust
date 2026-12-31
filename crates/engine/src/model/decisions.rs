//! Keeps what compaction decides in one model call.
//!
//! A middleware can make the messages smaller itself. After that it can end the call, and a middleware around it can put the old
//! messages back. The decision holds all the same: the messages that it hid are hidden for the rest of the run, together with their
//! summary.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::transcript::{Change, MessageList};
use agent_framework_core::{ChatContext, Middleware, MiddlewareFuture, Next};

/// The decisions of one model call. All copies are the same list.
#[derive(Clone, Default)]
pub(super) struct Decisions(Arc<Mutex<Vec<Change>>>);

impl Decisions {
    /// Takes the new decisions out of the messages.
    pub(super) fn take_from(&self, messages: &mut MessageList) {
        let changes = messages.take_changes();
        if !changes.is_empty() {
            let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            all.extend(changes);
        }
    }

    /// All decisions so far, for the run.
    pub(super) fn take(&self) -> Vec<Change> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The same chain. It looks at the messages before and after each middleware, so no middleware can lose a decision of another
    /// one.
    pub(super) fn around(
        &self,
        chain: &[Arc<dyn Middleware<ChatContext>>],
    ) -> Vec<Arc<dyn Middleware<ChatContext>>> {
        let keep = |middleware: &Arc<dyn Middleware<ChatContext>>| {
            let kept: Arc<dyn Middleware<ChatContext>> = Arc::new(Kept {
                middleware: Arc::clone(middleware),
                decisions: self.clone(),
            });
            kept
        };
        chain.iter().map(keep).collect()
    }
}

struct Kept {
    middleware: Arc<dyn Middleware<ChatContext>>,
    decisions: Decisions,
}

impl Middleware<ChatContext> for Kept {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            self.decisions.take_from(&mut context.request.messages);
            let end = self.middleware.handle(context, next).await;
            self.decisions.take_from(&mut context.request.messages);
            end
        })
    }
}
