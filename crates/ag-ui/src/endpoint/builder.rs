//! The settings of an endpoint.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};

use super::detached::DetachedRuns;
use super::turns::DirectRuns;
use super::{Access, Caller, Endpoint, EventSource, Refusal, Resolver, Shared};
use crate::ids::new_id;
use crate::run::RequestFacts;

/// Builds an [`Endpoint`].
#[must_use]
pub struct EndpointBuilder {
    source: Arc<dyn EventSource>,
    resolver: Option<Arc<Resolver>>,
    is_single_user: bool,
    default_state: JsonMap,
    keepalive: Option<Duration>,
    is_detached: bool,
    max_detached: usize,
    max_detached_per_scope: Option<usize>,
    detached_timeout: Duration,
    max_body: usize,
}

impl EndpointBuilder {
    pub(super) fn new(source: Arc<dyn EventSource>) -> Self {
        Self {
            source,
            resolver: None,
            is_single_user: false,
            default_state: JsonMap::new(),
            keepalive: Some(Duration::from_secs(15)),
            is_detached: false,
            max_detached: 32,
            max_detached_per_scope: None,
            detached_timeout: Duration::from_hours(1),
            max_body: 32 * 1024 * 1024,
        }
    }

    /// Says who the caller is, for example from the sign-in that a layer checked.
    ///
    /// The [scope](RequestFacts::scoped) of the answer divides everything: snapshots, sessions, approvals, workflows and
    /// checkpoints. It must not be empty. The context can also carry values for the tools, and a stop token.
    pub fn scope<F>(mut self, resolver: impl Fn(Caller) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<RequestFacts, Refusal>> + Send + 'static,
    {
        self.resolver = Some(Arc::new(move |caller| Box::pin(resolver(caller))));
        self
    }

    /// Says that all callers are one person. Never use it for callers with different rights.
    ///
    /// The scope is new after each start of the program. When conversations must stay, use [`scope`](Self::scope) with a
    /// fixed text.
    pub fn single_user(mut self) -> Self {
        self.is_single_user = true;
        self
    }

    /// The state for fields that neither the store nor the client has.
    pub fn default_state(mut self, state: JsonMap) -> Self {
        self.default_state = state;
        self
    }

    /// How long nothing can happen until the reader gets a sign of life. The default is 15 seconds. `None` sends none.
    ///
    /// It is a comment of the protocol for server-sent events, not an event.
    pub fn keepalive(mut self, time: Option<Duration>) -> Self {
        self.keepalive = time;
        self
    }

    /// Runs go on when the reader is gone, and the conversation is kept. Without it a run stops with its reader.
    ///
    /// A reader that comes back does not get the lost events. It gets the last state of the conversation with a request
    /// without messages. While a run works, its thread takes no other run (status 409).
    pub fn detached(mut self) -> Self {
        self.is_detached = true;
        self
    }

    /// How many detached runs can work at the same time. The default is 32. More requests get the status 503.
    pub fn max_detached(mut self, max: usize) -> Self {
        self.max_detached = max;
        self
    }

    /// How many detached runs of one scope can work at the same time. More requests of this scope get the status 429, and
    /// the other scopes keep their places.
    ///
    /// The default is a quarter of [`max_detached`](Self::max_detached), and at least one. With
    /// [`single_user`](Self::single_user) one person can use all places. A program that gives one scope to many people, for example to
    /// a whole company, must set the number: by default they have 8 places together.
    pub fn max_detached_per_scope(mut self, max: usize) -> Self {
        self.max_detached_per_scope = Some(max);
        self
    }

    /// How long a run can work after its reader is gone. The default is one hour.
    pub fn detached_timeout(mut self, timeout: Duration) -> Self {
        self.detached_timeout = timeout;
        self
    }

    /// The largest body in bytes. The default is 32 MiB. A larger one gets the status 413.
    pub fn max_body(mut self, bytes: usize) -> Self {
        self.max_body = bytes;
        self
    }

    /// The endpoint.
    ///
    /// # Errors
    ///
    /// It is not clear who the callers are, or a limit is zero.
    pub fn build(self) -> Result<Endpoint> {
        let wrong = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        if self.keepalive.is_some_and(|time| time.is_zero()) {
            return wrong("keepalive_seconds must be positive or None.");
        }
        if self.max_detached == 0 {
            return wrong("max_detached_runs must be greater than 0.");
        }
        if self.max_detached_per_scope == Some(0) {
            return wrong("max_detached_per_scope must be greater than 0.");
        }
        if self.detached_timeout.is_zero() {
            return wrong("detached_run_timeout_seconds must be positive.");
        }
        self.source.check()?;
        let access = match (self.resolver, self.is_single_user) {
            (None, false) => {
                return wrong(
                    "AG-UI endpoint authorization must be explicit. Set `scope` for a program with a sign-in, or `single_user`.",
                );
            }
            (Some(_), true) => {
                return wrong(
                    "Configure exactly one AG-UI authorization mode: `scope` or `single_user`.",
                );
            }
            (Some(resolver), false) => Access::Resolver(resolver),
            (None, true) => Access::SingleUser(format!("ag-ui:single-user:{}", new_id())),
        };
        let usual = if self.is_single_user {
            self.max_detached
        } else {
            (self.max_detached / 4).max(1)
        };
        let per_scope = self.max_detached_per_scope.unwrap_or(usual);
        let detached = self
            .is_detached
            .then(|| DetachedRuns::new(self.max_detached, per_scope, self.detached_timeout));
        Ok(Endpoint(Arc::new(Shared {
            source: self.source,
            access,
            default_state: self.default_state,
            keepalive: self.keepalive,
            detached,
            direct: DirectRuns::default(),
            max_body: self.max_body,
        })))
    }
}
