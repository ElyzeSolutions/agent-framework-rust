//! An agent that runs on a worker.

use std::fmt;

use agent_framework_core::types::{AgentResponse, Result};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest as AgentRequest, Session};

use super::handle::RunHandle;
use super::{DurableClient, RunAnswer, accepted};
use crate::backend::EntitySignal;
use crate::entity::RUN;
use crate::invalid;
use crate::names::AgentSessionId;
use crate::request::{RunRequest, check_can_travel};
use crate::session::{DurableSession, PLACE};

/// An agent that runs on a worker. It is an [`Agent`] as each other one.
///
/// - The conversation is on the worker. The [`Session`] of the caller has only its address. The first run gives an address to a
///   session that has none. A run without a session starts a new conversation.
/// - The answer comes as a whole. A reader of the stream gets it at the end, cut into updates.
/// - A dropped stream ends the waiting. The turn goes on.
/// - A turn that fails gives an answer with an error, and not an `Err`, because it is a finished turn of the conversation.
#[derive(Clone)]
pub struct RemoteAgent {
    pub(super) client: DurableClient,
    pub(super) name: String,
    info: AgentInfo,
}

impl RemoteAgent {
    pub(super) fn new(client: DurableClient, name: String) -> Result<Self> {
        client.version.name(&name)?;
        let info = AgentInfo {
            id: name.as_str().into(),
            name: Some(name.as_str().into()),
            description: Some(format!("Durable agent proxy for {name}").into()),
        };
        Ok(Self { client, name, info })
    }

    /// Sets the id for this program. The worker does not see it.
    #[must_use]
    pub fn with_id(mut self, id: &str) -> Self {
        self.info.id = id.into();
        self
    }

    /// The name of the agent on the worker.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A session for a new conversation. Its address has a random key.
    #[must_use]
    pub fn create_session(&self) -> DurableSession {
        DurableSession::at(&self.new_address())
    }

    /// A session of the program, for a new conversation when it has none.
    ///
    /// # Errors
    ///
    /// The session belongs to another agent, or its address cannot be read.
    pub fn open_session(&self, session: Session) -> Result<DurableSession> {
        let session = DurableSession::from(session);
        self.address(Some(&session))?;
        Ok(session)
    }

    fn new_address(&self) -> AgentSessionId {
        AgentSessionId::random(self.name.as_str()).with_version(self.client.version)
    }

    pub(super) fn address(&self, session: Option<&DurableSession>) -> Result<AgentSessionId> {
        let new = self.new_address();
        let Some(session) = session else {
            return Ok(new);
        };
        session.address_or(&new)?.checked_for(&self.name)
    }

    /// Sends a request and does not wait for its end. The request can have an id of the program: a second request with the same id in
    /// the same session does not run again, and gives the first answer.
    ///
    /// # Errors
    ///
    /// The request is not valid, the session belongs to another agent, or the scheduler did not take the request.
    pub async fn start(
        &self,
        request: &RunRequest,
        session: Option<&DurableSession>,
    ) -> Result<RunHandle> {
        let input = request.to_json()?;
        let mut handle = self.handle(self.address(session)?, request.correlation_id.as_str())?;
        handle.format.clone_from(&request.response_format);
        let signal = EntitySignal::new(handle.entity.clone(), RUN, Some(input));
        self.client.backend.signal(signal).await?;
        Ok(handle)
    }

    /// Finds a request again, for example after a restart of the program.
    ///
    /// # Errors
    ///
    /// The id is blank, or the conversation belongs to another agent.
    pub fn handle(
        &self,
        address: AgentSessionId,
        correlation_id: impl Into<String>,
    ) -> Result<RunHandle> {
        let correlation_id = correlation_id.into();
        if correlation_id.trim().is_empty() {
            return Err(invalid("The correlation id must have a character."));
        }
        let address = address.checked_for(&self.name)?;
        let entity = address.entity()?;
        Ok(RunHandle {
            client: self.client.clone(),
            address,
            entity,
            correlation_id,
            format: None,
        })
    }

    /// Sends a request and waits for its end. Without [`RunRequest::wait_for_response`] the answer says only `accepted`.
    ///
    /// # Errors
    ///
    /// As for [`Self::start`]. A turn that fails and a time that is over are answers, see [`RunHandle::answer`].
    pub async fn ask(
        &self,
        request: &RunRequest,
        session: Option<&DurableSession>,
    ) -> Result<RunAnswer> {
        let handle = self.start(request, session).await?;
        if request.wait_for_response {
            return Ok(handle.answer().await);
        }
        let now = self.client.clock.wall().into();
        Ok(RunAnswer::of(accepted(handle.correlation_id(), now)))
    }

    async fn run_once(self, request: AgentRequest) -> Result<AgentResponse> {
        check_can_travel(&request)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut run = RunRequest::compose(&request.input, request.options, id)?;
        run.created_at = Some(self.client.clock.wall().into());
        let session = request.session.map(DurableSession::from);
        Ok(self.ask(&run, session.as_ref()).await?.response)
    }
}

impl Agent for RemoteAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: AgentRequest) -> AgentStream {
        let agent = self.clone();
        let stop = request.stop.clone();
        let mut stream = AgentStream::generate(|out| async move {
            let answer = agent.run_once(request).await?;
            for update in answer.to_updates() {
                out.send(update).await;
            }
            Ok(answer)
        });
        stream.follow(&stop);
        stream
    }

    fn session_keys(&self) -> Vec<String> {
        vec![PLACE.to_owned()]
    }
}

impl fmt::Debug for RemoteAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteAgent")
            .field("name", &self.name)
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}
