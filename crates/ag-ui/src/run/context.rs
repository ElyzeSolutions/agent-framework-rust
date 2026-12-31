//! What the server knows about one request.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{StopToken, Values};
use agent_framework_telemetry::TelemetryConversation;

/// Facts about one request that never come from the client.
///
/// Fill them from the login of the person. The body of a request, [`RunInput`](crate::RunInput), cannot set any of them.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct RequestFacts {
    pub(crate) scope: Option<String>,
    pub(crate) approval_scope: Option<String>,
    pub(crate) default_state: JsonMap,
    pub(crate) values: Values,
    pub(crate) stop: StopToken,
}

/// Shows no value: it can have a secret of the caller.
impl std::fmt::Debug for RequestFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestFacts")
            .field("has_scope", &self.scope.is_some())
            .finish_non_exhaustive()
    }
}

impl RequestFacts {
    /// No scope: every caller sees the same threads. It is right only for a program with one user.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Who the caller is. Two scopes never see the snapshots and the approvals of each other, also with the same thread id.
    #[must_use]
    pub fn scoped(scope: impl Into<String>) -> Self {
        let scope = scope.into();
        Self {
            approval_scope: Some(scope.clone()),
            scope: Some(scope),
            ..Self::default()
        }
    }

    /// Another scope for the approvals, for example a team that decides together.
    #[must_use]
    pub fn approval_scope(mut self, scope: impl Into<String>) -> Self {
        self.approval_scope = Some(scope.into());
        self
    }

    /// The state for fields that neither the store nor the client has.
    #[must_use]
    pub fn default_state(mut self, state: JsonMap) -> Self {
        self.default_state = state;
        self
    }

    /// Values for the tools and the middleware of the agent.
    #[must_use]
    pub fn values(mut self, values: Values) -> Self {
        self.values = values;
        self
    }

    /// Stops the run in order when this token stops.
    #[must_use]
    pub fn stop(mut self, stop: StopToken) -> Self {
        self.stop = stop;
        self
    }
}

/// Facts about the run for tools and middleware. They find it in the [values](agent_framework_core::Values) of the run.
///
/// The model never gets them. All fields but `thread_id` and `run_id` come from the client: do not trust them.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunFacts {
    /// The id of the thread.
    pub thread_id: String,
    /// The id of the run.
    pub run_id: String,
    /// More values of the client.
    pub forwarded_props: Option<JsonMap>,
    /// The facts that the client gives to the agent.
    pub context: Vec<JsonMap>,
    /// The state at the start of the run.
    pub state: JsonMap,
}

/// The values for the agent. The spans of the run get the id of the thread when the client gave one: another id changes with each run.
pub(crate) fn run_values(values: Values, facts: RunFacts, has_thread_id: bool) -> Values {
    let thread_id = facts.thread_id.clone();
    let values = values.with(facts);
    if !has_thread_id || values.get::<TelemetryConversation>().is_some() {
        return values;
    }
    values.with(TelemetryConversation::new(thread_id))
}
