//! Middleware that this crate adds to each run.

use agent_framework_core::{Middleware, MiddlewareFuture, Next, Session, Stage};

/// Middleware that only watches the run for the screen. The program did not ask for it, so an agent that cannot run it says nothing.
pub(super) struct Watch<M>(pub(super) M);

impl<C: Stage, M: Middleware<C>> Middleware<C> for Watch<M> {
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
        self.0.handle(context, next)
    }

    fn session_keys(&self) -> Vec<String> {
        self.0.session_keys()
    }

    fn on_rejected(&self, session: &Session, request_ids: &[&str]) {
        self.0.on_rejected(session, request_ids);
    }

    fn is_optional(&self) -> bool {
        true
    }
}
