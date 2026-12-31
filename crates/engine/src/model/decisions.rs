//! Keeps what compaction decides in one model call.
//!
//! A middleware can make the messages smaller itself. After that it can end the call, and a middleware around it can put the old
//! messages back. The decision holds all the same: the messages that it hid are hidden for the rest of the run, together with their
//! summary.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::transcript::{Change, MessageKey, MessageList};
use agent_framework_core::{ChatContext, Middleware, MiddlewareFuture, Next};

/// The decisions of one model call. All copies are the same list.
#[derive(Clone, Default)]
pub(super) struct Decisions(Arc<Mutex<Vec<Change>>>);

impl Decisions {
    /// Takes the new decisions out of the messages.
    pub(super) fn take_from(&self, messages: &mut MessageList) {
        let refused = messages.take_refused();
        if refused > 0 {
            // Safe in a log: `refused` is a number.
            tracing::warn!(
                compaction_rejected_summary_count = refused,
                "Rejected {refused} compaction summary message(s) because their dependencies were not fully rooted in caller-owned \
                 messages or registered middleware replacements."
            );
        }
        let changes = messages.take_changes();
        if changes.is_empty() {
            return;
        }
        let new: HashSet<_> = changes.iter().map(subject).collect();
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|old| !new.contains(&subject(old)));
        drop(new);
        all.extend(changes);
    }

    /// Takes the new decisions, and shows all of them to the next strategy. Without this, it cannot know that a summary in the messages
    /// is one of the run, and the run would refuse a summary of this summary.
    pub(super) fn show_to(&self, messages: &mut MessageList) {
        self.take_from(messages);
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for change in all.iter() {
            messages.record(change.clone());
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

/// What a decision is about. A later decision about the same thing takes the place of the earlier one.
#[derive(PartialEq, Eq, Hash)]
enum Subject<'a> {
    Marks(MessageKey),
    Message(MessageKey),
    Summary(Option<&'a str>),
}

fn subject(change: &Change) -> Subject<'_> {
    match change {
        Change::Marks { key, .. } => Subject::Marks(*key),
        Change::Message { key, .. } => Subject::Message(*key),
        Change::Summary { message, .. } => Subject::Summary(message.message_id.as_deref()),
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
            self.decisions.show_to(&mut context.request.messages);
            let end = self.middleware.handle(context, next).await;
            self.decisions.take_from(&mut context.request.messages);
            end
        })
    }
}
