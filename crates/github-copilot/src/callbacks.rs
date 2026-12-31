//! Functions of this program that GitHub Copilot asks during a run.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{FunctionCall, Result};
use copilot_sdk::hooks::{HookContext, PreToolUseInput, PreToolUseOutput};
use copilot_sdk::rpc::PermissionDecision;
use copilot_sdk::{PermissionRequestData, RequestId, SessionId};
use serde_json::Value;

/// Decides whether a call of a tool of the framework may run. Only `Ok(true)` is a yes.
pub type ApprovalCallback =
    Arc<dyn Fn(FunctionCall) -> BoxFuture<'static, Result<bool>> + Send + Sync>;

/// Answers a question of Copilot. `None` leaves it for a person.
pub type PermissionCallback = Arc<
    dyn Fn(PermissionQuestion) -> BoxFuture<'static, Result<Option<PermissionDecision>>>
        + Send
        + Sync,
>;

/// Looks at a call before it runs.
pub type PreToolUseCallback = Arc<
    dyn Fn(PreToolUseInput, HookContext) -> BoxFuture<'static, Option<PreToolUseOutput>>
        + Send
        + Sync,
>;

/// Copilot asks whether it may do something. `Debug` does not show what: it can be the text of a file.
#[derive(Clone)]
#[non_exhaustive]
pub struct PermissionQuestion {
    /// The conversation.
    pub session_id: SessionId,
    /// The id of the question.
    pub request_id: RequestId,
    /// The question as the SDK reads it.
    pub data: PermissionRequestData,
}

impl PermissionQuestion {
    /// The question as Copilot asks it. The field `kind` says what it is about, for example `shell` or `write`.
    #[must_use]
    pub fn request(&self) -> Value {
        Value::from(&self.data)
    }
}

impl std::fmt::Debug for PermissionQuestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PermissionQuestion")
            .field("session_id", &self.session_id)
            .field("request_id", &self.request_id)
            .field("kind", &self.data.kind)
            .finish_non_exhaustive()
    }
}
