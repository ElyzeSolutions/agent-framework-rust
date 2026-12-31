//! One call of a tool.

use rmcp::model::{
    CallToolRequest, CallToolRequestParams, CallToolResponse, CallToolResult, ServerResult,
};
use rmcp::{Peer, RoleClient, ServiceError};
use serde_json::Value;

use super::direct;
use super::progress::Listeners;
use crate::progress::CallProgress;

/// Sends the calls of one tool.
pub(super) struct Caller<'a> {
    pub(super) peer: &'a Peer<RoleClient>,
    pub(super) listeners: &'a Listeners,
    /// Who hears how far the call is.
    pub(super) progress: Option<CallProgress>,
}

impl Caller<'_> {
    /// Sends one request. A question in place of a result is a normal answer.
    pub(super) async fn once(
        &self,
        params: CallToolRequestParams,
    ) -> Result<CallToolResponse, ServiceError> {
        let request = CallToolRequest::new(params).into();
        let listener = self.progress.clone();
        let listener = listener.map(|progress| (self.listeners, progress));
        match direct::send_heard(self.peer, request, listener).await? {
            ServerResult::CallToolResult(result) => Ok(CallToolResponse::Complete(result)),
            ServerResult::InputRequiredResult(questions) => {
                Ok(CallToolResponse::InputRequired(questions))
            }
            ServerResult::CreateTaskResult(task) => Ok(CallToolResponse::Task(task)),
            other => match without_content(other) {
                Some(result) => Ok(CallToolResponse::Complete(result)),
                None => Err(ServiceError::UnexpectedResponse),
            },
        }
    }
}

/// A result of a tool without the field `content`. The SDK reads it as a result of another kind, and it is still a result.
fn without_content(result: ServerResult) -> Option<CallToolResult> {
    let mut call = CallToolResult::default();
    match result {
        ServerResult::EmptyResult(_) => {}
        ServerResult::TaskAckResult(result) => {
            call.result_type = Some(result.result_type);
            call.meta = result.meta;
        }
        ServerResult::CustomResult(result) => {
            let Value::Object(mut fields) = result.0 else {
                return None;
            };
            let meta = fields.remove("_meta")?;
            if !fields.is_empty() {
                return None;
            }
            call.meta = Some(serde_json::from_value(meta).ok()?);
        }
        _ => return None,
    }
    Some(call)
}
