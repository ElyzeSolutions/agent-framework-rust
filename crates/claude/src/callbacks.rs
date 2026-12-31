//! Functions of this program that Claude Code asks during a run.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result, shown_arguments};
use agent_framework_core::{ApprovalQuestion, BoxFuture};

/// Decides whether a call of a tool of the framework may run. Only `Ok(true)` is a yes.
pub type ApprovalCallback =
    Arc<dyn Fn(ApprovalQuestion) -> BoxFuture<'static, Result<bool>> + Send + Sync>;

/// Decides about a call that Claude Code itself asks for.
pub type PermissionCallback =
    Arc<dyn Fn(PermissionQuestion) -> BoxFuture<'static, Result<PermissionAnswer>> + Send + Sync>;

/// Claude Code asks whether a call may run.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PermissionQuestion {
    /// The tool, for example `Bash`.
    pub tool_name: String,
    /// The arguments as Claude gave them. To show them to a person, use [`shown_input`](Self::shown_input).
    pub input: JsonMap,
    /// The names of the arguments that the program sets when this tool of the framework runs. Their values in `input` do not count.
    pub forced_arguments: BTreeSet<String>,
    /// The id of the call.
    pub tool_use_id: Option<String>,
    /// Everything that Claude Code says about the question, for example `title` and `decision_reason`.
    pub details: JsonMap,
}

impl PermissionQuestion {
    /// The arguments as a person must see them. One that the program sets has the text
    /// [`SET_BY_THE_PROGRAM`](agent_framework_core::types::SET_BY_THE_PROGRAM) in place of the value of the model.
    #[must_use]
    pub fn shown_input(&self) -> JsonMap {
        shown_arguments(self.input.clone(), &self.forced_arguments)
    }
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
