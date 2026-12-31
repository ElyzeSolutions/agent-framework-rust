//! An agent that runs on a worker.

use std::fmt;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, Delivery, Emitter, RunRequest as AgentRequest, Session,
    StopReason, StopToken,
};
use futures_util::StreamExt;

use super::handle::RunHandle;
use super::{DurableClient, RunAnswer, accepted};
use crate::backend::EntitySignal;
use crate::entity::RUN;
use crate::invalid;
use crate::live::LiveKind;
use crate::names::AgentSessionId;
use crate::request::{DurableRunRequest, check_can_travel};
use crate::session::{DurableSession, PLACE};

/// An agent that runs on a worker. It is an [`Agent`] as each other one.
///
/// - The conversation is on the worker. The [`Session`] of the caller has only its address. The first run gives an address to a
///   session that has none. A run without a session starts a new conversation.
/// - The answer comes as a whole. A reader of the stream gets it at the end, cut into updates. With a
///   [channel](DurableClient::with_live) it gets the parts while the agent writes them.
/// - A dropped stream ends the waiting. The turn goes on. The stop token of a run stops the turn too, when there is a channel.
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
        request: &DurableRunRequest,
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

    /// Sends a request and waits for its end. Without [`DurableRunRequest::wait_for_response`] the answer says only `accepted`.
    ///
    /// # Errors
    ///
    /// As for [`Self::start`]. A turn that fails and a time that is over are answers, see [`RunHandle::answer`].
    pub async fn ask(
        &self,
        request: &DurableRunRequest,
        session: Option<&DurableSession>,
    ) -> Result<RunAnswer> {
        let handle = self.start(request, session).await?;
        if request.wait_for_response {
            return Ok(handle.answer().await);
        }
        Ok(RunAnswer::of(self.accepted(&handle)))
    }

    fn accepted(&self, handle: &RunHandle) -> AgentResponse {
        accepted(handle.correlation_id(), self.client.clock.wall().into())
    }

    /// Sends a run, and says whether its caller waits.
    async fn send(&self, request: AgentRequest) -> Result<(RunHandle, bool)> {
        check_can_travel(&request)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut run = DurableRunRequest::compose(&request.input, request.options, id)?;
        run.created_at = Some(self.client.clock.wall().into());
        let session = request.session.map(DurableSession::from);
        let handle = self.start(&run, session.as_ref()).await?;
        Ok((handle, run.wait_for_response))
    }
}

impl Agent for RemoteAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: AgentRequest) -> AgentStream {
        let agent = self.clone();
        let caller = request.stop.clone();
        let is_live = agent.client.live.is_some();
        let own = StopToken::new();
        let stop = own.clone();
        let work = move |out: Emitter<AgentResponseUpdate>| async move {
            let wants_parts = is_live && request.delivery == Delivery::Streamed;
            let (handle, waits) = tokio::select! {
                biased;
                sent = agent.send(request) => sent?,
                reason = stop.stopped() => return Err(cancelled(reason)),
            };
            if !waits {
                let answer = agent.accepted(&handle);
                send_whole(&out, &answer).await;
                return Ok(answer);
            }
            tokio::select! {
                biased;
                answer = follow(&handle, &out, wants_parts) => Ok(answer),
                reason = stop.stopped() => Err(stopped(&handle, reason, is_live).await),
            }
        };
        let mut stream = AgentStream::generate_with(own, work);
        stream.follow(&caller);
        stream
    }

    fn session_keys(&self) -> Vec<String> {
        vec![PLACE.to_owned()]
    }
}

/// Gives the parts of the answer to the reader, and then the whole answer.
///
/// A reader of a stream cannot throw away a part. So after a gap, or when the turn started again, it gets no more parts. The answer at
/// the end of the stream is always whole.
async fn follow(
    handle: &RunHandle,
    out: &Emitter<AgentResponseUpdate>,
    wants_parts: bool,
) -> AgentResponse {
    let (mut is_sent, mut has_gap) = (false, false);
    if wants_parts {
        let mut updates = std::pin::pin!(handle.updates(None));
        while let Some(Ok(update)) = updates.next().await {
            match update.kind {
                LiveKind::Update(update) if !has_gap => {
                    is_sent = true;
                    out.send(*update).await;
                }
                LiveKind::Started => has_gap = is_sent,
                LiveKind::Missing => has_gap = true,
                _ => {}
            }
        }
    }
    let answer = handle.answer().await.response;
    // An error at the end was not in the parts.
    if !is_sent || answer.additional_properties.contains_key("durable_status") {
        send_whole(out, &answer).await;
    }
    answer
}

async fn send_whole(out: &Emitter<AgentResponseUpdate>, answer: &AgentResponse) {
    for update in answer.to_updates() {
        out.send(update).await;
    }
}

/// The caller stopped the run. A reader that closed the stream only had enough, and the turn goes on.
async fn stopped(handle: &RunHandle, reason: StopReason, is_live: bool) -> Error {
    if is_live
        && !reason.is_closed()
        && let Err(error) = handle.stop().await
    {
        tracing::warn!(kind = ?error.kind(), "a durable turn goes on after its caller stopped it");
    }
    cancelled(reason)
}

fn cancelled(reason: StopReason) -> Error {
    Error::new(ErrorKind::Cancelled, "The run was stopped.").with_detail(reason)
}

impl fmt::Debug for RemoteAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteAgent")
            .field("name", &self.name)
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}
