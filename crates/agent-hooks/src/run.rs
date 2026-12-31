//! The state of one run: its emitter, and the order of its events.

use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_engine::SaveGate;
use agent_hooks::{
    AgentContext, AgentContextBuilder, EnforcementMode, InterceptionBlocked, InterceptionEmitter,
    InterceptionRecord,
};
use serde_json::Value;
use tokio::sync::{Mutex, MutexGuard};

use crate::block::Refusal;
use crate::limits;
use crate::settings::Bundle;

/// An emitter with the builder that numbers its events. Both belong together: one session of the contract has one of each.
pub(crate) struct Pair {
    pub(crate) emitter: InterceptionEmitter,
    pub(crate) builder: AgentContextBuilder,
}

/// One session of the contract. Its events wait for each other, so two tools that run at once still give one order.
pub(crate) struct Contract {
    /// Nobody can change it later. It is outside of the lock, so the end of a stopped run does not wait for a hook of another run.
    mode: EnforcementMode,
    pair: Mutex<Pair>,
}

impl Contract {
    pub(crate) fn new(emitter: InterceptionEmitter, builder: AgentContextBuilder) -> Arc<Self> {
        Arc::new(Self {
            mode: emitter.mode(),
            pair: Mutex::new(Pair { emitter, builder }),
        })
    }

    pub(crate) async fn lock(&self) -> MutexGuard<'_, Pair> {
        self.pair.lock().await
    }

    /// True when a no of a hook counts. Else the hooks only watch.
    pub(crate) fn is_enforced(&self) -> bool {
        self.mode == EnforcementMode::Enforce
    }
}

/// What the three middleware of one run share. It is in the values of the run, so an agent inside of a tool has its own.
#[derive(Clone)]
pub(crate) struct Run {
    pub(crate) bundle: Arc<Bundle>,
    pub(crate) contract: Arc<Contract>,
    /// The program opened the session, and it closes it. Then the run has no event for its start and its end.
    pub(crate) is_host_owned: bool,
    /// The saves that wait for `output`.
    pub(crate) gate: SaveGate,
    /// The gate of a check around the hooks. The saves of each model call wait for it too.
    pub(crate) outer_gate: Option<SaveGate>,
}

/// What a hook changed.
pub(crate) struct Changed {
    pub(crate) before: Value,
    pub(crate) after: Value,
}

impl Run {
    /// Finds the run that this middleware belongs to.
    ///
    /// # Errors
    ///
    /// The agent middleware of the same bundle did not start this run. Nobody would write down the event in the right session, so
    /// the work must not go on.
    pub(crate) fn of<'a>(
        values: &'a Values,
        bundle: &Arc<Bundle>,
        seam: &str,
    ) -> Result<&'a Self, Error> {
        let Some(run) = values.get::<Self>() else {
            let text = format!(
                "agent-hooks {seam} middleware was invoked without an active agent-hooks run. The middleware set of the agent hooks must be installed as one unit on an agent."
            );
            return Err(Error::new(ErrorKind::MiddlewareFailure, text));
        };
        if !Arc::ptr_eq(&run.bundle, bundle) {
            let text = format!(
                "agent-hooks {seam} middleware found an active agent-hooks run owned by a different agent-hooks middleware bundle. Install exactly one set of agent hooks per agent."
            );
            return Err(Error::new(ErrorKind::MiddlewareFailure, text));
        }
        Ok(run)
    }

    /// Shows one event to the hooks and waits for all of them.
    ///
    /// The answer is what they changed; `None` when the value is as it was.
    pub(crate) async fn emit(
        &self,
        make: impl FnOnce(&mut AgentContextBuilder) -> AgentContext,
    ) -> Result<Option<Changed>, Refusal> {
        let mut pair = self.contract.lock().await;
        let mut context = make(&mut pair.builder);
        let before = context.get("target").cloned().unwrap_or_default();
        let end = pair.emitter.emit(&mut context).await;
        self.forget_records(&mut pair);
        drop(pair);
        let after = end
            .map_err(|blocked: InterceptionBlocked| Refusal::from(blocked))?
            .target;
        if after == before {
            return Ok(None);
        }
        limits::check(&before, &after)?;
        Ok(Some(Changed { before, after }))
    }

    /// Shows an event that nobody can stop.
    pub(crate) async fn tell(
        &self,
        make: impl FnOnce(&mut AgentContextBuilder) -> AgentContext,
    ) -> InterceptionRecord {
        let mut pair = self.contract.lock().await;
        let mut context = make(&mut pair.builder);
        let record = pair.emitter.emit_unchecked(&mut context).await;
        self.forget_records(&mut pair);
        record
    }

    /// Only a record sink can read the records of a run. The emitter would keep them until the end of the run.
    fn forget_records(&self, pair: &mut Pair) {
        if !self.is_host_owned {
            pair.emitter.take_records();
        }
    }
}

/// How a run ended, in the words of the contract.
#[derive(Debug, Clone, Copy)]
pub(crate) enum End {
    Completed,
    Failed,
    Cancelled,
}

impl End {
    pub(crate) fn of(error: &Error) -> Self {
        if error.kind() == ErrorKind::Cancelled {
            Self::Cancelled
        } else {
            Self::Failed
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Tells the hooks one time that the run is over, however it ends.
///
/// When the run is dropped, a task says it. The task also does the work in the normal case: so a caller that goes away in this moment
/// does not cut the last event into two halves.
pub(crate) struct Trail(Option<Run>);

impl Trail {
    pub(crate) fn open(run: &Run) -> Self {
        Self((!run.is_host_owned).then(|| run.clone()))
    }

    pub(crate) async fn close(&mut self, end: End) {
        let Some(run) = self.0.take() else { return };
        let work = async move {
            run.tell(|builder| builder.agent_shutdown(end.as_str()))
                .await;
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                if runtime.spawn(work).await.is_err() {
                    tracing::warn!(
                        "agent-hooks failed to emit agent_shutdown; the session trail is incomplete."
                    );
                }
            }
            // Without tokio nobody can finish the work later.
            Err(_) => work.await,
        }
    }
}

impl Drop for Trail {
    fn drop(&mut self) {
        let Some(run) = self.0.take() else { return };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(
                "agent-hooks could not emit agent_shutdown for a dropped run: there is no tokio runtime."
            );
            return;
        };
        runtime.spawn(async move {
            run.tell(|builder| builder.agent_shutdown(End::Cancelled.as_str()))
                .await;
        });
    }
}
