//! One message, for a function of the program.

use std::collections::HashMap;
use std::fmt;

use agent_framework_a2a::protocol::{Message, Task};
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_foundry_hosting::RequestContext;
use serde_json::Value;

/// A message to work on, for a function that makes an agent or a workflow.
///
/// `Debug` shows nothing that the caller wrote.
#[derive(Clone)]
#[non_exhaustive]
pub struct HostedA2ARequest {
    /// Who asks, as the service says it. Use only this value for a decision about rights.
    pub context: RequestContext,
    /// The message.
    pub message: Message,
    /// The id of the task.
    pub task_id: String,
    /// The id of the conversation. The caller can choose it.
    pub context_id: String,
    /// The task as it waits, when the message continues one.
    pub task: Option<Task>,
    /// More data of the request.
    pub metadata: Option<HashMap<String, Value>>,
}

impl fmt::Debug for HostedA2ARequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedA2ARequest")
            .field("context", &self.context)
            .field("task_id", &self.task_id)
            .field("parts", &self.message.parts.len())
            .field("continues", &self.task.is_some())
            .finish_non_exhaustive()
    }
}

/// Tools find here who asks. All of it comes from the headers of the service.
pub(crate) fn asker(context: &RequestContext) -> HostedRequest {
    let mut hosted = HostedRequest::new();
    if let Some(user) = &context.user_id {
        hosted = hosted.user(user.to_string());
    }
    if let Some(call) = &context.call_id {
        hosted = hosted.call(call.as_str());
    }
    hosted
}
