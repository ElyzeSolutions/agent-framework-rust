//! Help for an agent whose work happens in another program or service.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Result};
use agent_framework_core::{
    Agent, AgentContext, AgentInfo, AgentStream, Endpoint, FinishedTurn, Halt, MiddlewareFuture,
    Next, RunRequest, Turn, Values,
};
use agent_framework_engine::{HeldTurn, SaveGate};

use crate::{OwnKeys, Providers, RunEnd};

/// Runs the middleware of a request around `start`, which makes the stream of one run.
///
/// An agent that is no [`ChatAgent`](crate::ChatAgent) calls it with itself in its [`respond`](Agent::respond). A
/// middleware can call `start` a second time, or answer without it. The stream follows the stop token of the request.
///
/// `start` finds in the values of the request who runs, and the [`OwnKeys`] of the agent and of the middleware. The tools of the run
/// need these values.
///
/// A middleware can hold the saves of a run back with a [`SaveGate`]. `start` does not find the gate in the values, so an agent inside of
/// a tool saves at once. The agent ends its run with [`finish_run`], which knows the gate.
///
/// Only the agent middleware works here. The other program calls its model and its tools itself, so chat middleware and tool middleware
/// never see these calls. A run that has some writes a warning.
pub fn with_middleware<S>(agent: &impl Agent, request: RunRequest, start: S) -> AgentStream
where
    S: Fn(RunRequest) -> AgentStream + Send + Sync + 'static,
{
    if !(request.middleware.chat.is_empty() && request.middleware.tool.is_empty()) {
        tracing::warn!(
            agent = %agent.info().id,
            "this agent calls its model and its tools outside of the framework, so the chat middleware and the tool middleware of the run do not see these calls"
        );
    }
    let stop = request.stop.clone();
    let info = agent.info().clone();
    let tools = if request.middleware.agent.is_empty() {
        Vec::new()
    } else {
        agent.tools()
    };
    let approvals = request.middleware.agent.iter();
    let approvals = approvals.flat_map(|middleware| middleware.session_keys());
    let keys = OwnKeys::new(agent.session_keys())
        .with_approvals(agent.approval_keys())
        .with_approvals(approvals);
    let start = Start {
        info: info.clone(),
        keys,
        start: Arc::new(start),
    };
    let mut stream = if request.middleware.agent.is_empty() {
        start.run(request)
    } else {
        AgentStream::from_future(async move {
            let chain = request.middleware.agent.clone();
            let mut context = AgentContext::new(info, request).with_tools(tools);
            context.metadata.typed_mut().insert(start.keys.clone());
            match Next::new(&chain, &start).run(&mut context).await {
                Ok(()) | Err(Halt::Stop) => {}
                Err(Halt::Fail(error)) => return Err(error),
            }
            // A middleware may end the run without an answer.
            let empty = || AgentStream::from_response(AgentResponse::default());
            Ok(context.reply.unwrap_or_else(empty))
        })
    };
    stream.follow(&stop);
    stream
}

/// Runs the providers after a good run of an agent that uses [`with_middleware`], and gives its answer.
///
/// When a middleware holds the saves back, the providers wait for its decision. Without a yes they never see the answer. When the
/// middleware changes the answer, they get only the changed one.
///
/// # Errors
///
/// A provider failed. The error of a provider that waited goes to the middleware.
pub async fn finish_run(providers: &Providers, mut turn: FinishedTurn) -> Result<AgentResponse> {
    let gate = turn.values.typed_mut().remove::<RunSaves>();
    let gate = gate.and_then(|saves| saves.0);
    let answer = turn.answer.clone();
    providers.finish(turn, RunEnd::Run, gate.as_ref()).await?;
    Ok(answer)
}

/// The gate of one run, under a type that only this module knows. Each run has its own value, also without a gate. So an agent inside
/// of a tool never waits for the gate of the outer run.
#[derive(Clone)]
struct RunSaves(Option<SaveGate>);

/// The turns that wait at the gate of a run that [`with_middleware`] started.
pub(crate) fn waiting_of(turn: &Turn) -> Vec<HeldTurn> {
    let gate = turn.values.get::<RunSaves>();
    let gate = gate.and_then(|saves| saves.0.as_ref());
    gate.map_or_default(|gate| gate.waiting(&turn.session))
}

/// The gate belongs to the agent that has this run as its tool, not to the run.
pub(crate) fn forget_outer_gate(values: &mut Values) {
    values.typed_mut().remove::<RunSaves>();
}

struct Start<S> {
    info: AgentInfo,
    keys: OwnKeys,
    start: Arc<S>,
}

impl<S: Fn(RunRequest) -> AgentStream> Start<S> {
    fn run(&self, mut request: RunRequest) -> AgentStream {
        let gate = request.values.typed_mut().remove::<SaveGate>();
        let values = request.values.with(self.info.clone());
        request.values = values.with(self.keys.clone()).with(RunSaves(gate));
        (self.start)(request)
    }
}

impl<S> Endpoint<AgentContext> for Start<S>
where
    S: Fn(RunRequest) -> AgentStream + Send + Sync + 'static,
{
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        context.reply = Some(self.run(context.request.clone()));
        Box::pin(std::future::ready(Ok(())))
    }

    /// A middleware that works in the stream of its answer starts the agent from there, for example a loop.
    fn shared(&self) -> Option<Arc<dyn Endpoint<AgentContext>>> {
        Some(Arc::new(Self {
            info: self.info.clone(),
            keys: self.keys.clone(),
            start: Arc::clone(&self.start),
        }))
    }
}
