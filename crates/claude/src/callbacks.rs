//! Functions of this program that Claude Code asks during a run.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{FunctionCall, JsonMap, Result};

/// Decides whether a call of a tool of the framework may run. Only `Ok(true)` is a yes.
pub type ApprovalCallback =
    Arc<dyn Fn(FunctionCall) -> BoxFuture<'static, Result<bool>> + Send + Sync>;

/// Decides about a call that Claude Code itself asks for.
pub type PermissionCallback =
    Arc<dyn Fn(PermissionQuestion) -> BoxFuture<'static, Result<PermissionAnswer>> + Send + Sync>;

/// Claude Code asks whether a call may run.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PermissionQuestion {
    /// The tool, for example `Bash`.
    pub tool_name: String,
    /// The arguments.
    pub input: JsonMap,
    /// The id of the call.
    pub tool_use_id: Option<String>,
    /// Everything that Claude Code says about the question, for example `title` and `decision_reason`.
    pub details: JsonMap,
}

/// The answer to a [`PermissionQuestion`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum PermissionAnswer {
    /// The call runs, with these arguments when there are some.
    Allow {
        /// Other arguments.
        input: Option<JsonMap>,
    },
    /// The call does not run.
    Deny {
        /// Claude reads why.
        message: String,
        /// The whole run ends.
        interrupt: bool,
    },
}

type HookCall = dyn Fn(JsonMap) -> BoxFuture<'static, Result<JsonMap>> + Send + Sync;

/// A function that Claude Code calls at an event, for example before each tool. It gets and gives JSON in the form of the hooks of
/// Claude Code.
#[derive(Clone)]
pub struct Hook {
    pub(crate) event: String,
    pub(crate) matcher: Option<String>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) call: Arc<HookCall>,
}

impl Hook {
    /// A function for an event such as `PreToolUse`. An empty object changes nothing.
    pub fn new<F, B>(event: impl Into<String>, call: F) -> Self
    where
        F: Fn(JsonMap) -> B + Send + Sync + 'static,
        B: Future<Output = Result<JsonMap>> + Send + 'static,
    {
        Self {
            event: event.into(),
            matcher: None,
            timeout: None,
            call: Arc::new(move |input| Box::pin(call(input))),
        }
    }

    /// Only for tools with these names, for example `Edit|Write`.
    #[must_use]
    pub fn matcher(mut self, matcher: impl Into<String>) -> Self {
        self.matcher = Some(matcher.into());
        self
    }

    /// How long Claude Code waits for the answer.
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

impl fmt::Debug for Hook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hook")
            .field("event", &self.event)
            .field("matcher", &self.matcher)
            .finish_non_exhaustive()
    }
}
