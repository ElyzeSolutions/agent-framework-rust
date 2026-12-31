//! Several agents at the same time.

use durabletask::local_host::entity_call_failure;
use durabletask::task_registry::Orchestration;

use super::agent::{OrchestratedAgent, read_for};
use crate::client::RunAnswer;
use crate::entity::RUN;
use crate::request::DurableRunRequest;
use crate::session::DurableSession;

/// One question of [`ask_all`].
#[derive(Debug, Clone)]
pub struct AgentCall {
    agent: OrchestratedAgent,
    request: DurableRunRequest,
    session: DurableSession,
}

impl AgentCall {
    /// A question for this agent in this session. Make the request with [`OrchestratedAgent::request`]. The caller always waits for
    /// the answer, also when the request says something else.
    #[must_use]
    pub fn new(
        agent: OrchestratedAgent,
        request: DurableRunRequest,
        session: DurableSession,
    ) -> Self {
        Self {
            agent,
            request: DurableRunRequest {
                wait_for_response: true,
                ..request
            },
            session,
        }
    }
}

/// Asks all these agents at the same time, and waits until each of them is done. The answers have the order of the calls.
///
/// Two calls for the same session run one after the other, in their order.
///
/// ```no_run
/// # use agent_framework_core::{ChatOptions, types::Message};
/// # use agent_framework_durable::{OrchestratedAgent, durabletask::task_registry::Orchestration};
/// # use agent_framework_durable::orchestration::{AgentCall, ask_all};
/// # use serde_json::{Value, json};
/// fn opinions(context: &mut Orchestration<'_, '_>, topic: Value) -> anyhow::Result<Value> {
///     let topic = Message::user(topic.as_str().unwrap_or_default());
///     let mut calls = Vec::new();
///     for name in ["optimist", "pessimist"] {
///         let agent = OrchestratedAgent::new(name)?;
///         let session = agent.create_session(context)?;
///         let request = agent.request(context, &[topic.clone()], ChatOptions::default())?;
///         calls.push(AgentCall::new(agent, request, session));
///     }
///     let answers = ask_all(context, &calls)?;
///     Ok(json!(answers.iter().map(|one| one.response.text()).collect::<Vec<_>>()))
/// }
/// ```
///
/// # Errors
///
/// As for [`OrchestratedAgent::ask`]. When an agent refuses its request, the first of these errors comes after the others are done.
pub fn ask_all(
    context: &mut Orchestration<'_, '_>,
    calls: &[AgentCall],
) -> anyhow::Result<Vec<RunAnswer>> {
    let mut ready = Vec::with_capacity(calls.len());
    for call in calls {
        let entity = call.agent.entity(&call.session)?;
        ready.push((entity, call.request.to_json()?));
    }
    let mut group = context.concurrent_tasks()?;
    let mut open = Vec::with_capacity(calls.len());
    for (entity, input) in &ready {
        open.push(group.entity(entity, RUN, Some(input))?);
    }
    let mut answers = Vec::with_capacity(calls.len());
    let mut refused = None;
    for (task, call) in open.into_iter().zip(calls) {
        match group.wait(task) {
            Ok(answer) => answers.push(read_for(&call.request, answer)),
            // All other errors are for the scheduler: the orchestration must wait.
            Err(error) if entity_call_failure(&error).is_some() => {
                refused = refused.or(Some(error));
            }
            Err(error) => return Err(error),
        }
    }
    match refused {
        Some(error) => Err(error),
        None => Ok(answers.into_iter().collect::<Result<_, _>>()?),
    }
}
