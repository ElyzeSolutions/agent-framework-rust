//! Help for an agent whose work happens in another program or service.

use std::sync::Arc;

use agent_framework_core::types::AgentResponse;
use agent_framework_core::{
    Agent, AgentContext, AgentInfo, AgentStream, Endpoint, Halt, MiddlewareFuture, Next, RunRequest,
};

use crate::OwnKeys;

/// Runs the middleware of a request around `start`, which makes the stream of one run.
///
/// An agent that is no [`ChatAgent`](crate::ChatAgent) calls it with itself in its [`respond`](Agent::respond). A
/// middleware can call `start` a second time, or answer without it. The stream follows the stop token of the request.
///
/// `start` finds in the values of the request who runs, and the [`OwnKeys`] of the agent and of the middleware. The tools of the run
/// need these values.
pub fn with_middleware<S>(agent: &impl Agent, request: RunRequest, start: S) -> AgentStream
where
    S: Fn(RunRequest) -> AgentStream + Send + Sync + 'static,
{
    let stop = request.stop.clone();
    let info = agent.info().clone();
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
            let mut context = AgentContext::new(info, request);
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

struct Start<S> {
    info: AgentInfo,
    keys: OwnKeys,
    start: Arc<S>,
}

impl<S: Fn(RunRequest) -> AgentStream> Start<S> {
    fn run(&self, mut request: RunRequest) -> AgentStream {
        let values = request.values.with(self.info.clone());
        request.values = values.with(self.keys.clone());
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
