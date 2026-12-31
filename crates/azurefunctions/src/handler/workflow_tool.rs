//! A workflow as a tool of the MCP server of the host.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::Backend;
use agent_framework_durable::backend::RunPhase;
use serde_json::Value;

use super::AppHandler;
use super::owner::parts_of_tool;
use super::run::random_id;
use super::workflow::failed;
use crate::answer::{failure_text, outputs_text, started_text};
use crate::mcp::WorkflowToolCall;

impl AppHandler {
    /// Runs a workflow as a tool and gives its outputs as a text. `context` is the JSON text of the host about the call.
    ///
    /// When the time of [`AppSettings::polling`](crate::AppSettings::polling) is over, for example because the workflow asks a person,
    /// the text says that the run goes on, with its id. It is no error: a model would call the tool again and start a second run.
    ///
    /// # Errors
    ///
    /// The call is not valid, or the workflow failed.
    pub async fn call_workflow_tool(
        &self,
        workflow: &str,
        backend: Arc<dyn Backend>,
        context: &str,
    ) -> Result<String> {
        let hosted = self.known_workflow(workflow)?;
        let call = WorkflowToolCall::read(context)?;
        let id = self.run_id(&random_id(), || parts_of_tool(&call.headers))?;
        let input = if hosted.takes_text {
            Value::String(call.input)
        } else {
            serde_json::from_str(&call.input).unwrap_or(Value::String(call.input))
        };
        let client = self.client_of(hosted, Arc::clone(&backend))?;
        let started = client.start_as(&id, input).await;
        started.map_err(|error| failed(&error))?;
        if let Err(error) = client.outputs(&id).await {
            tracing::debug!(kind = ?error.kind(), "a tool waited for a workflow without outputs");
        }
        let state = backend.run(&id).await.ok().flatten();
        let Some(state) = state.filter(|state| state.phase.is_final()) else {
            return Ok(started_text(&hosted.name, &id));
        };
        if state.phase == RunPhase::Completed {
            return Ok(outputs_text(&state));
        }
        let text = format!("Workflow execution failed: {}", failure_text(&state));
        Err(Error::new(ErrorKind::Workflow, text))
    }
}
