//! What a tool can know and do besides its arguments.

use std::sync::Arc;
use std::time::Instant;

use super::{LiveTools, ResultProperties};
use crate::{Progress, RunControl, Session, StopToken, Values};

/// The context of one tool call. The model sees nothing of it.
#[derive(Debug, Clone, Default)]
pub struct ToolContext {
    /// The session of the run.
    pub session: Option<Session>,
    /// Values of the program, for example the person who asks.
    pub values: Values,
    /// The id of the run.
    pub run_id: Arc<str>,
    /// The framework id of this one call. It is unique in the conversation.
    pub id: String,
    /// The id of the provider. It can repeat.
    pub call_id: String,
    /// The tools of the run. The tool can add and remove some.
    pub tools: LiveTools,
    /// Tells the reader of the run how far the tool is.
    pub progress: Progress,
    /// JSON for the result of this call. The model does not see it.
    pub result_properties: ResultProperties,
    /// Steers the run.
    pub control: RunControl,
    /// Tells when somebody stops the run.
    pub stop: StopToken,
    /// The time when the run must end.
    pub deadline: Option<Instant>,
}
