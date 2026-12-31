//! A durable agent as a step.

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_core::{ChatOptions, Session};
use chrono::{DateTime, Utc};
use durabletask::EntityId;
use durabletask::task_registry::Orchestration;
use serde::Deserialize;
use serde_json::Value;

use crate::client::{RunAnswer, accepted};
use crate::entity::RUN;
use crate::invalid;
use crate::names::{AddressVersion, AgentSessionId};
use crate::request::DurableRunRequest;
use crate::session::DurableSession;
use crate::state::has_types;

/// A durable agent as a step of an orchestration.
///
/// The orchestration does not hold a worker while the agent works. After a restart it goes on with the answer that the agent gave.
///
/// ```no_run
/// # use agent_framework_core::types::Message;
/// # use agent_framework_durable::{OrchestratedAgent, durabletask::task_registry::Orchestration};
/// # use serde_json::{Value, json};
/// fn report(context: &mut Orchestration<'_, '_>, topic: Value) -> anyhow::Result<Value> {
///     let writer = OrchestratedAgent::new("writer")?;
///     let session = writer.create_session(context)?;
///     let question = Message::user(topic.as_str().unwrap_or_default());
///     let answer = writer.run(context, &[question], &session)?;
///     Ok(json!(answer.text()))
/// }
/// ```
#[derive(Debug, Clone)]
pub struct OrchestratedAgent {
    name: String,
    version: AddressVersion,
}

impl OrchestratedAgent {
    /// The agent with this name. Nobody checks here that a worker has it.
    ///
    /// # Errors
    ///
    /// The name is empty.
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let (name, version) = (name.into(), AddressVersion::default());
        version.name(&name)?;
        Ok(Self { name, version })
    }

    /// Sets the generation of the addresses of new sessions. A session that has an address keeps it.
    ///
    /// Instances that run now must not see a change of it. Give the new code a new version of the orchestration.
    #[must_use]
    pub fn with_version(mut self, version: AddressVersion) -> Self {
        self.version = version;
        self
    }

    /// The name of the agent on the worker.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A session for a new conversation. It is the same one each time the code runs again.
    ///
    /// # Errors
    ///
    /// The orchestration waits or ended.
    pub fn create_session(
        &self,
        context: &mut Orchestration<'_, '_>,
    ) -> anyhow::Result<DurableSession> {
        let key = context.context.new_uuid()?;
        // The id of a session is random when nobody gives one, and here it must stay the same.
        let session = DurableSession::from(Session::with_id(key.as_str()));
        let address = AgentSessionId::new(self.name.as_str(), key).with_version(self.version);
        session.set_address(&address);
        Ok(session)
    }

    /// A request with ids and the time of the orchestration. Change it as you like, and give it to [`Self::ask`].
    ///
    /// # Errors
    ///
    /// The orchestration waits or ended, or the options have a tool.
    pub fn request(
        &self,
        context: &mut Orchestration<'_, '_>,
        input: &[Message],
        options: ChatOptions,
    ) -> anyhow::Result<DurableRunRequest> {
        let id = context.context.new_uuid()?;
        let mut request = DurableRunRequest::compose(input, options, id)?;
        request.created_at = Some(now(context)?);
        request.orchestration_id = Some(context.context.instance_id.to_owned());
        Ok(request)
    }

    /// Runs one turn of the agent and waits for its answer.
    ///
    /// A turn that fails gives an answer with an error, see [`RunAnswer::response`].
    ///
    /// # Errors
    ///
    /// The orchestration must wait, or the entity refused the request. Send the error on with `?`.
    pub fn run(
        &self,
        context: &mut Orchestration<'_, '_>,
        input: &[Message],
        session: &DurableSession,
    ) -> anyhow::Result<AgentResponse> {
        let request = self.request(context, input, ChatOptions::default())?;
        Ok(self.ask(context, &request, session)?.response)
    }

    /// Runs one turn with this request. Without [`DurableRunRequest::wait_for_response`] the answer says only `accepted`.
    ///
    /// # Errors
    ///
    /// As for [`Self::run`]. Also when the session belongs to another agent, or the answer has another form than the request wants.
    pub fn ask(
        &self,
        context: &mut Orchestration<'_, '_>,
        request: &DurableRunRequest,
        session: &DurableSession,
    ) -> anyhow::Result<RunAnswer> {
        let entity = self.entity(session)?;
        let input = request.to_json()?;
        if !request.wait_for_response {
            context.signal_entity(&entity, RUN, Some(&input))?;
            let answer = accepted(&request.correlation_id, now(context)?);
            return Ok(RunAnswer::of(answer));
        }
        let answer = context.call_entity(&entity, RUN, Some(&input))?;
        Ok(read_for(request, answer)?)
    }

    pub(super) fn entity(&self, session: &DurableSession) -> Result<EntityId> {
        let address = session.address()?;
        // A random address here would be another one each time the code runs again.
        let address = address.ok_or_else(|| {
            invalid(
                "The session has no address. Make it with `create_session` in the orchestration.",
            )
        })?;
        address.checked_for(&self.name)?.entity()
    }
}

/// The time of the orchestration.
pub(super) fn now(context: &Orchestration<'_, '_>) -> anyhow::Result<DateTime<Utc>> {
    let time = context.context.current_utc_datetime()?;
    let nanos = u32::try_from(time.nanos).unwrap_or_default();
    DateTime::from_timestamp(time.seconds, nanos)
        .ok_or_else(|| anyhow::anyhow!("the orchestration has no valid time"))
}

/// The answer to this request.
pub(super) fn read_for(request: &DurableRunRequest, answer: Value) -> Result<RunAnswer> {
    let answer = read(answer)?.with_value(request.response_format.as_ref(), true);
    answer.ok_or_else(|| invalid("The answer of the durable agent has another form."))
}

/// The errors do not show the text. A newer program can name a version, and then this program does not guess.
pub(crate) fn read(mut answer: Value) -> Result<RunAnswer> {
    let no_answer = || invalid("The durable agent gave something that is not an answer.");
    if !answer.is_object() {
        return Err(no_answer());
    }
    if answer
        .get("type")
        .is_some_and(|kind| kind != "agent_response")
    {
        return Err(invalid(
            "Response type must be 'agent_response'. The durable agent gave something that is not an answer.",
        ));
    }
    let version = answer.get("_durable_response_version");
    if version.is_some_and(|version| version.as_u64() != Some(1)) {
        return Err(invalid("Unsupported durable response version."));
    }
    let value = answer.get("value").cloned();
    let messages = answer.get_mut("messages").and_then(Value::as_array_mut);
    for message in messages.into_iter().flatten() {
        let message = message.as_object_mut().ok_or_else(no_answer)?;
        // Python does not look at this field.
        message.remove("type");
        if !has_types(message) {
            return Err(no_answer());
        }
    }
    let response = AgentResponse::deserialize(answer).map_err(|_| no_answer())?;
    Ok(RunAnswer {
        value,
        ..RunAnswer::of(response)
    })
}
