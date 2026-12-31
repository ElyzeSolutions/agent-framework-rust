//! The agent that talks to another agent.

use std::sync::Arc;

use a2a::AgentCard;
use a2a_client::{A2AClient, Transport};
use agent_framework_agent::Providers;
use agent_framework_core::types::{AgentResponse, ContinuationToken, Raw, Result};
use agent_framework_core::{
    Agent, AgentContext, AgentInfo, AgentStream, Endpoint, Halt, MiddlewareFuture, Next,
    RunRequest, Session,
};

use super::A2AAgentBuilder;
use super::forward::Forwarded;
use super::items::Reader;
use super::request::{Client, get_task};
use super::task::Seen;
use crate::convert::{A2ASession, TaskToken};

/// An agent on another machine, reached over the A2A protocol.
///
/// Each run sends its last message, and the other agent keeps the conversation. The [`Session`] holds only the ids of the
/// conversation and of the last task, see [`A2ASession`].
///
/// - `options.extra["background"] = true`: the run does not wait for a long task. The answer has a continuation token.
/// - `options.continuation_token`: the run sends nothing and follows this task. [`poll_task`](Self::poll_task) asks one time.
///
/// The other options, the tools, the limits and the compaction of a run stay here: the other agent has its own.
///
/// ```no_run
/// use agent_framework_a2a::A2AAgent;
/// use agent_framework_core::{AgentExt, Session, types::Result};
///
/// # async fn example() -> Result<()> {
/// let agent = A2AAgent::builder().url("https://agents.example/guide").build().await?;
/// let session = Session::new();
/// let answer = agent.run("What is the capital of France?").session(&session).await?;
/// println!("{}", answer.text());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct A2AAgent(pub(super) Arc<Parts>);

pub(super) struct Parts {
    pub info: AgentInfo,
    pub client: Client,
    pub card: Option<AgentCard>,
    /// The other agent did not say that it cannot stream.
    pub can_stream: bool,
    pub providers: Providers,
    pub forwarded: Forwarded,
}

impl A2AAgent {
    /// Starts the settings of an agent.
    pub fn builder() -> A2AAgentBuilder {
        A2AAgentBuilder::default()
    }

    /// The client of the protocol, for calls that a run does not make, for example to cancel a task.
    #[must_use]
    pub fn client(&self) -> &A2AClient<Box<dyn Transport>> {
        &self.0.client
    }

    /// The card of the other agent, when the program gave one.
    #[must_use]
    pub fn card(&self) -> Option<&AgentCard> {
        self.0.card.as_ref()
    }

    /// The id of the conversation at the other agent. Telemetry names a conversation with it.
    #[must_use]
    pub fn conversation_id(session: &Session) -> Option<String> {
        A2ASession::of(session).context_id
    }

    /// Asks one time for a task that works in the background. The answer has a token as long as the task works.
    ///
    /// # Errors
    ///
    /// The token is not one of an A2A agent, or the other agent failed.
    pub async fn poll_task(&self, token: &ContinuationToken) -> Result<AgentResponse> {
        let task_id = TaskToken::try_from(token)?.task_id;
        let task = get_task(&self.0.client, task_id.clone()).await?;
        let reader = Reader {
            agent: self.0.info.clone(),
            background: true,
            streamed: false,
            occurrence: task_id,
        };
        let updates = reader.task(task.clone(), &Seen::default())?;
        if updates.is_empty() {
            return Ok(AgentResponse {
                response_id: Some(task.id.clone()),
                agent_id: Some(self.0.info.id.to_string()),
                raw: Raw::new(task),
                ..AgentResponse::default()
            });
        }
        AgentResponse::from_updates(updates)
    }

    fn start(&self, request: RunRequest) -> AgentStream {
        let agent = self.clone();
        let stop = request.stop.clone();
        let mut stream = AgentStream::generate(move |out| async move {
            super::run::run(&agent.0, request, out).await
        });
        stream.follow(&stop);
        stream
    }
}

impl Agent for A2AAgent {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        if request.middleware.agent.is_empty() {
            return self.start(request);
        }
        let agent = self.clone();
        let stop = request.stop.clone();
        let mut stream = AgentStream::from_future(async move {
            let chain = request.middleware.agent.clone();
            let mut context = AgentContext::new(agent.info().clone(), request);
            match Next::new(&chain, &agent).run(&mut context).await {
                Ok(()) | Err(Halt::Stop) => {}
                Err(Halt::Fail(error)) => return Err(error),
            }
            // A middleware may end the run without an answer.
            let empty = || AgentStream::from_response(AgentResponse::default());
            Ok(context.reply.unwrap_or_else(empty))
        });
        stream.follow(&stop);
        stream
    }

    // The conversation is in the service id of the session, and the agent has no middleware of its own. So there are no other keys.

    fn provider_keys(&self) -> Vec<String> {
        let providers = self.0.providers.iter();
        providers.map(|provider| provider.id().to_owned()).collect()
    }

    fn history_keys(&self) -> Vec<String> {
        let histories = self.0.providers.histories();
        histories
            .map(|history| history.store.id().to_owned())
            .collect()
    }
}

impl Endpoint<AgentContext> for A2AAgent {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            context.reply = Some(self.start(context.request.clone()));
            Ok(())
        })
    }
}

impl std::fmt::Debug for A2AAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("A2AAgent").field(&self.0.info).finish()
    }
}
