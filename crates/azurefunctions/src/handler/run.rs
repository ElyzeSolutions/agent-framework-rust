//! The route `agents/{name}/run`.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::{
    AgentSessionId, DurableClient, DurableRunRequest, DurableSession, RunHandle,
};
use http::StatusCode;
use serde_json::Value;

use super::AppHandler;
use super::owner::parts_of;
use crate::answer::AgentReply;
use crate::app::HostedAgent;
use crate::{AgentCall, HttpReply, HttpRequest, RequestError};

impl AppHandler {
    /// Answers a request to an agent of the app.
    ///
    /// The caller waits for the answer of the agent, or gets the status 202 at once. When the time of
    /// [`AppSettings::polling`](crate::AppSettings::polling) is over the status is 202, too: the turn goes on. The caller gets its answer
    /// with the same `correlationId` in the same conversation, and the agent does not run again. An answer in JSON has both ids. An
    /// answer that is a text has them in the headers `x-ms-correlation-id` and `x-ms-session-id`.
    ///
    /// Without [`AppSettings::owner`](crate::AppSettings::owner) the app does not check who the caller is: each caller with the key of the
    /// function can go on with each conversation whose id it knows. Ids that the app makes are random.
    pub async fn run_agent(
        &self,
        agent: &str,
        client: &DurableClient,
        request: &HttpRequest,
    ) -> HttpReply {
        let call = match AgentCall::read(request, self.0.settings.body_limit) {
            Ok(call) => call,
            Err(refusal) => {
                let reply = AgentReply {
                    format: refusal.format,
                    uses_old_names: refusal.uses_old_names,
                    session_id: None,
                };
                return reply.refused(&refusal.error);
            }
        };
        if call.uses_old_names {
            tracing::warn!(
                "Deprecated agent HTTP field names were used. Use sessionId and waitForResponse for new code."
            );
        }
        let mut reply = AgentReply {
            format: call.format,
            uses_old_names: call.uses_old_names,
            session_id: call.session_id.as_deref(),
        };
        let known = self.known(agent);
        let found = known.and_then(|agent| {
            let id = call.session_id.as_deref();
            self.conversation(&agent.name, id, || parts_of(request))
        });
        let conversation = match found {
            Ok(conversation) => conversation,
            Err(error) => return reply.refused(&error),
        };
        reply.session_id = Some(&conversation.id);
        if let Err(error) = call.check_message() {
            return reply.refused(&error);
        }
        let id = (call.correlation_id.clone()).unwrap_or_else(random_id);
        let handle = match start(client, &conversation.address, call.to_request(&id)).await {
            Ok(handle) => handle,
            Err(error) => return reply.refused(&error),
        };
        if !call.wait_for_response {
            return reply.accepted(&call.message, &id);
        }
        let answer = handle.answer().await;
        reply.finished(&call.message, &id, &answer)
    }

    fn known(&self, agent: &str) -> Result<&HostedAgent, RequestError> {
        let found = self.0.agents.get(&agent.to_lowercase());
        found.ok_or_else(|| {
            RequestError::with_status("The app has no such agent.", StatusCode::NOT_FOUND)
        })
    }
}

pub(super) fn random_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Sends the request to the agent. An error has a text for the caller, and nothing that the scheduler said.
pub(super) async fn start(
    client: &DurableClient,
    address: &AgentSessionId,
    request: Value,
) -> Result<RunHandle, RequestError> {
    let refused = |error: Error| {
        tracing::warn!(kind = ?error.kind(), "a request to an agent did not start");
        match error.kind() {
            ErrorKind::InvalidValue => RequestError::new("The request is not valid."),
            _ => RequestError::with_status(
                "The agent cannot be reached now. Try again later.",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        }
    };
    let request = DurableRunRequest::from_json(request).map_err(refused)?;
    let agent = client.agent(address.name.as_str()).map_err(refused)?;
    let session = DurableSession::at(address);
    agent.start(&request, Some(&session)).await.map_err(refused)
}
