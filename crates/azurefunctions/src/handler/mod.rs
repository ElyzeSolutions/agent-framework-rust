//! The running app: it does what the host asks for.

mod clients;
mod run;
mod server;
mod tool;
mod triggers;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::{AddressVersion, AgentSessionId, DurableClient, Runner, Tasks};
use http::StatusCode;
use serde_json::json;

use crate::app::{AppSettings, HostedAgent, Work};
use crate::host::{Invocation, Outcome};
use crate::manifest::{CLIENT, CONTEXT, REQUEST};
use crate::{FunctionDefinition, HttpReply, RequestError};
use clients::Clients;

/// A running app. A clone is the same app.
///
/// [`FunctionApp::serve`](crate::FunctionApp::serve) is enough for a program that a Functions host starts. The methods here are for a
/// program that has its own server, or its own connection to the scheduler.
#[derive(Clone)]
pub struct AppHandler(Arc<Inner>);

struct Inner {
    settings: AppSettings,
    /// By name in small letters.
    agents: BTreeMap<String, HostedAgent>,
    functions: Vec<FunctionDefinition>,
    /// By name of the function in small letters.
    works: HashMap<String, Work>,
    runner: Runner,
    clients: Clients,
}

impl AppHandler {
    pub(crate) fn new(
        settings: AppSettings,
        agents: BTreeMap<String, HostedAgent>,
        plan: Vec<(FunctionDefinition, Work)>,
        tasks: Tasks,
    ) -> Self {
        let works = plan.iter();
        let works = works.map(|(function, work)| (function.name().to_lowercase(), work.clone()));
        Self(Arc::new(Inner {
            works: works.collect(),
            functions: plan.into_iter().map(|(function, _)| function).collect(),
            settings,
            agents,
            runner: Runner::new(Arc::new(tasks)),
            clients: Clients::default(),
        }))
    }

    /// The functions of the app.
    #[must_use]
    pub fn functions(&self) -> &[FunctionDefinition] {
        &self.0.functions
    }

    /// Does one call of the Functions host: `body` is what the host sent to `/{function}`. Gives the status and the JSON for the host.
    ///
    /// Each problem is an answer, because a text about it could have a part of a conversation.
    pub async fn invoke(&self, function: &str, body: &[u8]) -> (StatusCode, String) {
        let Some(work) = self.0.works.get(&function.to_lowercase()) else {
            tracing::warn!("the host asks for a function that the app does not have");
            let body = json!({"error": "The app has no such function."});
            return (StatusCode::NOT_FOUND, body.to_string());
        };
        let done = match Invocation::read(body) {
            Ok(call) => self.work(work, &call).await,
            Err(error) => Err(error),
        };
        let outcome = done.unwrap_or_else(|error| {
            // Safe in a log: `function` is a name that the app has. Another one did not come here.
            tracing::error!(function, kind = ?error.kind(), "a function failed");
            Outcome::Failed
        });
        outcome.into_parts()
    }

    async fn work(&self, work: &Work, call: &Invocation) -> Result<Outcome> {
        let runner = &self.0.runner;
        Ok(match work {
            Work::Health => Outcome::Http(self.health()),
            Work::Run(agent) => {
                let request = call.request(REQUEST)?;
                let reply = match self.client(call).await {
                    Ok(client) => self.run_agent(agent, &client, &request).await,
                    Err(error) => {
                        tracing::error!(kind = ?error.kind(), "the app does not reach the scheduler");
                        unreachable_scheduler()
                    }
                };
                Outcome::Http(reply)
            }
            Work::Tool(agent) => {
                let context = call.text(CONTEXT)?;
                let client = self.client(call).await?;
                Outcome::Value(self.call_tool(agent, &client, &context).await?.into())
            }
            Work::Entity => triggers::entity(runner, call).await,
            Work::Orchestration => triggers::orchestration(runner, call).await,
            Work::Activity(name) => triggers::activity(runner, name, call).await,
        })
    }

    async fn client(&self, call: &Invocation) -> Result<DurableClient> {
        let backend = self.0.clients.of_binding(&call.text(CLIENT)?).await?;
        let client = DurableClient::new(backend).with_polling(self.0.settings.polling);
        Ok(client.with_version(self.0.settings.address_version))
    }

    /// The answer of the route `health`.
    #[must_use]
    pub fn health(&self) -> HttpReply {
        let agents = self.0.agents.values();
        let agents: Vec<_> = agents
            .map(|agent| {
                json!({
                    "name": agent.name,
                    "http_endpoint_enabled": agent.http_endpoint,
                    "mcp_tool_enabled": agent.mcp_tool,
                })
            })
            .collect();
        let count = agents.len();
        let body = json!({"status": "healthy", "agents": agents, "agent_count": count});
        HttpReply::json(StatusCode::OK, &body)
    }

    /// Takes no new work and waits for the running one. Work that needs longer than `grace` goes back to the scheduler.
    pub async fn stop(&self, grace: Duration) {
        self.0.runner.stop(grace).await;
    }

    /// The conversation that a caller means. An address in the id loses its agent: a caller cannot leave the agent of the route.
    fn address(&self, agent: &str, id: Option<&str>) -> Result<AgentSessionId, RequestError> {
        let Some(id) = id else {
            let version = self.0.settings.address_version;
            return Ok(AgentSessionId::random(agent).with_version(version));
        };
        let refused = |why: &str| RequestError::new(format!("Invalid session ID: {why}"));
        let address = AgentSessionId::parse(id, Some(agent), None)
            .map_err(|_| refused("its generation is not known."))?;
        // The Python programs that use the same conversations cannot have another key.
        let name = address.entity_name().unwrap_or_default();
        EntityId::python(&name, &address.key)
            .map_err(|_| refused("its key must have a character and no '@'."))?;
        Ok(address)
    }
}

impl fmt::Debug for AppHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppHandler")
            .field("settings", &self.0.settings)
            .field("functions", &self.0.functions)
            .finish_non_exhaustive()
    }
}

/// The id of a conversation as its caller can send it again.
fn text_of(address: &AgentSessionId) -> String {
    match address.version {
        AddressVersion::V1 => address.key.clone(),
        AddressVersion::V2 => address.to_string(),
    }
}

fn unreachable_scheduler() -> HttpReply {
    HttpReply::error(&RequestError::with_status(
        "The agent cannot be reached now. Try again later.",
        StatusCode::SERVICE_UNAVAILABLE,
    ))
}
