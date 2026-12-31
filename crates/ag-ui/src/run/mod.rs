//! One run of an agent for a screen.
//!
//! 1. `start` reads the request, compares it with what the server knows, and answers all requests that need no agent.
//! 2. `follow` runs the agent and turns its updates into events.
//! 3. `finish` closes what is open, keeps the conversation and ends the run.

mod cleaning;
mod close;
mod confirm;
mod context;
mod decision;
mod finish;
mod follow;
mod history;
mod input;
mod legacy;
mod notes;
mod options;
pub(crate) mod payload;
mod permits;
mod record;
mod session;
mod shared_state;
mod start;
mod watch;
mod work;

use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{Agent, OwnerMark, ResponseStream, StopToken, share};

use crate::approvals::ApprovalStore;
use crate::ownership::{self, Refused};
use crate::protocol::{Event, RunInput};

#[cfg(feature = "workflows")]
pub(crate) use context::run_values;
pub use context::{RequestFacts, RunFacts};
#[cfg(feature = "workflows")]
pub(crate) use input::without_decisions;
pub use options::{AgUiOptions, ConversationKeeper};
pub(crate) use watch::Watch;

/// The events of one run. The stream has no other answer.
pub type EventStream = ResponseStream<Event, ()>;

/// An agent for a screen that speaks AG-UI.
///
/// ```no_run
/// use agent_framework_ag_ui::{AgUiAgent, RequestFacts, RunInput};
/// use agent_framework_core::{Agent, types::Result};
///
/// # async fn show(agent: impl Agent + 'static, input: RunInput) -> Result<()> {
/// let agent = AgUiAgent::new(agent);
/// let mut events = agent.run(input, RequestFacts::scoped("tenant-1/person-7"));
/// while let Some(event) = events.next().await {
///     println!("{}", event?.type_name());
/// }
/// # Ok(())
/// # }
/// ```
///
/// A copy is the same agent, with the same approvals.
#[derive(Clone)]
pub struct AgUiAgent(Arc<Parts>);

struct Parts {
    agent: Arc<dyn Agent>,
    options: AgUiOptions,
    approvals: Arc<ApprovalStore>,
    /// To whom the agent belongs, when it keeps something and cannot say it itself.
    owner: OwnerMark,
}

impl std::fmt::Debug for AgUiAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgUiAgent")
            .field("agent", self.0.agent.info())
            .field("options", &self.0.options)
            .finish_non_exhaustive()
    }
}

impl AgUiAgent {
    /// An agent with the default options.
    #[must_use]
    pub fn new(agent: impl Agent + 'static) -> Self {
        Self::with_options(agent, AgUiOptions::new())
    }

    /// An agent with these options.
    #[must_use]
    pub fn with_options(agent: impl Agent + 'static, options: AgUiOptions) -> Self {
        Self::with_approvals(agent, options, Arc::new(ApprovalStore::new()))
    }

    /// An agent with these options and this store for its approvals. Two agents of one program can use the same store only when
    /// their threads never have the same id.
    ///
    /// An agent that remembers something ([`Agent::keeps_state`]) and cannot say to whom it belongs ([`Agent::own_state`]) must not be
    /// behind two of these. Each one notes by itself who uses the agent, so two people could see one state. A workflow can say it.
    #[must_use]
    pub fn with_approvals(
        agent: impl Agent + 'static,
        options: AgUiOptions,
        approvals: Arc<ApprovalStore>,
    ) -> Self {
        Self(Arc::new(Parts {
            agent: share(agent, |it| it),
            options,
            approvals,
            owner: OwnerMark::new(),
        }))
    }

    /// The agent that works.
    #[must_use]
    pub fn agent(&self) -> &Arc<dyn Agent> {
        &self.0.agent
    }

    /// The options.
    #[must_use]
    pub fn options(&self) -> &AgUiOptions {
        &self.0.options
    }

    /// The approvals that wait.
    #[must_use]
    pub fn approvals(&self) -> &Arc<ApprovalStore> {
        &self.0.approvals
    }

    /// Runs the agent for one request. Nothing starts before the first read, a dropped stream stops the run at once, and a stop
    /// token ends it in order.
    ///
    /// A failure of the agent is an error of the stream. A request that does not fit, for example an answer to a question that
    /// nobody asked, is a `RUN_ERROR` event with a code.
    pub fn run(&self, input: RunInput, context: RequestFacts) -> EventStream {
        let agent = self.clone();
        let stop = StopToken::new();
        let outer = context.stop.clone();
        let inner = stop.clone();
        let mut events = ResponseStream::generate_with(stop, move |out| async move {
            mark_feature_used(features::AG_UI);
            start::run(agent, input, context, out, inner).await
        });
        events.follow(&outer);
        events
    }

    /// Makes the scope the owner of what the agent keeps itself, or says why it cannot run.
    fn claim(&self, scope: Option<&str>) -> Result<(), Refused> {
        ownership::claim_agent(&self.0.agent, &self.0.owner, scope)
    }

    /// The server keeps the id of the conversation at the service, and the client has only an id of the server.
    fn hides_service_id(&self) -> bool {
        self.0.options.conversation == ConversationKeeper::Service
    }

    fn has_service(&self) -> bool {
        self.0.options.conversation != ConversationKeeper::Client
    }
}
