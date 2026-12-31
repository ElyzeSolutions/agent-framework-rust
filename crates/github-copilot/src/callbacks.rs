//! Functions of this program that GitHub Copilot asks during a run.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result, shown_arguments};
use agent_framework_core::{ApprovalQuestion, BoxFuture};
use copilot_sdk::hooks::{HookContext, PreToolUseInput, PreToolUseOutput};
use copilot_sdk::rpc::PermissionDecision;
use copilot_sdk::{PermissionRequestData, RequestId, SessionId};
use serde_json::Value;

use crate::approvals::arguments_field;

/// Decides whether a call of a tool of the framework may run. Only `Ok(true)` is a yes.
pub type ApprovalCallback =
    Arc<dyn Fn(ApprovalQuestion) -> BoxFuture<'static, Result<bool>> + Send + Sync>;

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
    /// The names of the arguments that the program sets when this tool of the framework runs. Their values in the question do not count.
    pub forced_arguments: BTreeSet<String>,
}

impl PermissionQuestion {
    /// The question as Copilot asks it. The field `kind` says what it is about, for example `shell` or `write`.
    ///
    /// To show it to a person, use [`shown_request`](Self::shown_request).
    #[must_use]
    pub fn request(&self) -> Value {
        Value::from(&self.data)
    }

    /// The question as a person must see it. An argument that the program sets has the text
    /// [`SET_BY_THE_PROGRAM`](agent_framework_core::types::SET_BY_THE_PROGRAM) in place of the value of the model.
    #[must_use]
    pub fn shown_request(&self) -> Value {
        let mut request = self.request();
        if !self.forced_arguments.is_empty()
            && let Some(field) = arguments_field(&request)
            && let Some(request) = request.as_object_mut()
        {
            let arguments = match request.remove(field) {
                Some(Value::Object(arguments)) => arguments,
                _ => JsonMap::new(),
            };
            let shown = shown_arguments(arguments, &self.forced_arguments);
            request.insert(field.to_owned(), shown.into());
        }
        request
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
