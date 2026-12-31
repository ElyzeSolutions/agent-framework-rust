//! A session of the contract that the program owns.

use std::sync::Arc;

use agent_framework_core::MiddlewareSet;
use agent_hooks::{
    AgentContext, AgentContextBuilder, InterceptionBlocked, InterceptionEmitter, InterceptionRecord,
};
use tokio::sync::Mutex;

use crate::run::{Pair, SharedPair};
use crate::settings::{Bundle, bundle};

/// One session of the contract over several runs. All copies are the same session.
///
/// This is `create_agent_hooks_middleware_from_emitter` of the Python version. The runs give their events from `input` to `output`. The
/// program itself opens and closes the session:
///
/// ```
/// use agent_framework_agent_hooks::HostSession;
/// use agent_framework_agent_hooks::sdk::{AgentContextBuilder, InterceptionBlocked, InterceptionEmitter};
///
/// # async fn example(emitter: InterceptionEmitter) -> Result<(), Box<InterceptionBlocked>> {
/// // `emitter` has its hooks, and a time limit from `set_timeout`.
/// let session = HostSession::new(emitter, AgentContextBuilder::new("desk", "my-program", "session-1"));
/// session.emit(|builder| builder.agent_startup(Vec::new())).await?;
/// let middleware = session.middleware();
/// // Runs of an agent with this middleware.
/// session.emit_unchecked(|builder| builder.agent_shutdown("completed")).await;
/// # Ok(())
/// # }
/// ```
///
/// - Only one event at a time goes through a session. So a hook of a session must not start an agent with the same session, and must
///   not call it: it would wait for itself.
/// - The emitter has no time limit when nobody calls its `set_timeout`. Then a hook that hangs holds all runs of the session.
/// - The emitter keeps its records. Take them with [`take_records`](Self::take_records), or set a limit with `set_max_records`.
#[derive(Clone)]
pub struct HostSession(SharedPair);

impl HostSession {
    /// A session with this emitter. The builder numbers its events.
    #[must_use]
    pub fn new(emitter: InterceptionEmitter, builder: AgentContextBuilder) -> Self {
        Self(Arc::new(Mutex::new(Pair { emitter, builder })))
    }

    /// The middleware for the agents of this session. Put it into each of them, before all other middleware.
    #[must_use]
    pub fn middleware(&self) -> MiddlewareSet {
        bundle(Bundle::HostOwned(Arc::clone(&self.0)))
    }

    /// Shows an event of the program to the hooks.
    ///
    /// # Errors
    ///
    /// A hook said no.
    pub async fn emit(
        &self,
        make: impl FnOnce(&mut AgentContextBuilder) -> AgentContext,
    ) -> Result<InterceptionRecord, Box<InterceptionBlocked>> {
        let mut pair = self.0.lock().await;
        let mut context = make(&mut pair.builder);
        let outcome = pair.emitter.emit(&mut context).await?;
        Ok(outcome.record)
    }

    /// Shows an event that goes on in each case, for example the end of the session.
    pub async fn emit_unchecked(
        &self,
        make: impl FnOnce(&mut AgentContextBuilder) -> AgentContext,
    ) -> InterceptionRecord {
        let mut pair = self.0.lock().await;
        let mut context = make(&mut pair.builder);
        pair.emitter.emit_unchecked(&mut context).await
    }

    /// Gives all records so far away, in order. The session does not keep them any more.
    pub async fn take_records(&self) -> Vec<InterceptionRecord> {
        self.0.lock().await.emitter.take_records()
    }
}
