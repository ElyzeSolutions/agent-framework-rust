//! An agent as a tool of the MCP server of the host.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::DurableClient;
use serde_json::json;

use super::AppHandler;
use super::owner::parts_of_tool;
use super::run::{random_id, start};
use crate::McpCall;
use crate::answer::End;

impl AppHandler {
    /// Runs an agent as a tool and gives its text back. `context` is the JSON text of the host about the call.
    ///
    /// The tool always asks this agent, also when the id of the conversation has the name of another one.
    ///
    /// # Errors
    ///
    /// The call is not valid, the agent failed, or its time was over.
    pub async fn call_tool(
        &self,
        agent: &str,
        client: &DurableClient,
        context: &str,
    ) -> Result<String> {
        let call = McpCall::read(context)?;
        let agent = self.0.agents.get(&agent.to_lowercase());
        let agent = agent
            .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "The app has no such agent."))?;
        let id = call.session_id.as_deref();
        let request = || parts_of_tool(&call.headers);
        let conversation = self.conversation(&agent.name, id, request)?;
        let request = json!({
            "message": call.query,
            "role": "user",
            "correlationId": random_id(),
            "request_response_format": "text",
        });
        let handle = start(client, &conversation.address, request).await?;
        let answer = handle.answer().await;
        let end = End::of(&answer.response);
        if end.is_success() {
            return Ok(end.response.unwrap_or_default());
        }
        let text = match (end.outcome, end.error) {
            (Some(outcome), Some(error)) => {
                format!("Agent response unavailable (outcome: {outcome}): {error}")
            }
            (None, Some(error)) => format!("Agent execution failed: {error}"),
            (_, None) => "Agent execution failed: the agent is still at work.".to_owned(),
        };
        Err(Error::new(ErrorKind::Other, text))
    }
}
