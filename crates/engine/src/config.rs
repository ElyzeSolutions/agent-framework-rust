//! The settings of the loop.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    Clock, Compaction, MiddlewareSet, RunLimits, SystemClock, Tool, join_tools,
};

use crate::limits;

/// The settings of a [`ToolLoop`](crate::ToolLoop). The defaults are the ones of the Python version.
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a switch of its own, and a program sets it by its name"
)]
pub struct LoopConfig {
    /// `false`: a run is one model call. The caller gets the answer with its open calls.
    pub is_enabled: bool,
    /// The limits of a run. A request can have its own.
    pub limits: RunLimits,
    /// The calls of one answer run side by side. Without it they run one after the other.
    pub is_parallel: bool,
    /// A call with an unknown name stops the run with an error. Without it the model gets a result that says so.
    pub stops_on_unknown_tool: bool,
    /// The model sees the text of the error when a tool fails. Without it, it only sees that the tool failed.
    pub shows_errors_to_model: bool,
    /// The log can have the text of an error of a tool or of the service. Such a text can hold private data. The switch for private data
    /// of the telemetry allows it too.
    pub logs_private_data: bool,
    /// Each request to the model has a span and its measurements. Without it only the run and the tools have them, for example because
    /// the client has spans of its own.
    pub observes_requests: bool,
    /// Tools that the model does not get from the loop, but that it knows from another place. A call to one of them goes back to the
    /// caller.
    pub host_tools: Vec<Tool>,
    /// Middleware around each model call and around each tool call. It is outside of the middleware of a request.
    /// Middleware around an agent has no place here: the loop does not know the agent.
    pub middleware: MiddlewareSet,
    /// How a request to the model becomes smaller, when the request of the run does not say it.
    pub compaction: Compaction,
    /// The time.
    pub clock: Arc<dyn Clock>,
}

impl Default for LoopConfig {
    fn default() -> Self {
        Self {
            is_enabled: true,
            limits: RunLimits::default(),
            is_parallel: true,
            stops_on_unknown_tool: false,
            shows_errors_to_model: false,
            logs_private_data: false,
            observes_requests: true,
            host_tools: Vec::new(),
            middleware: MiddlewareSet::new(),
            compaction: Compaction::default(),
            clock: Arc::new(SystemClock),
        }
    }
}

impl LoopConfig {
    /// Checks the settings.
    ///
    /// # Errors
    ///
    /// A limit has a value that makes no sense, two different host tools have one name, or the middleware has an agent part.
    pub fn validate(&self) -> Result<()> {
        limits::validate(&self.limits)?;
        // Without this error, a policy of the program would never run, and nobody would know.
        if !self.middleware.agent.is_empty() {
            let text = "A client supports only chat and function middleware, and a set cannot be partially installed. Give agent middleware to the agent.";
            return Err(Error::new(ErrorKind::Middleware, text));
        }
        join_tools(&mut Vec::new(), &self.host_tools)
    }
}
