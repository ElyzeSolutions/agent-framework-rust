//! Help for an agent whose work happens in another program or service.

use agent_framework_core::types::AgentResponse;
use agent_framework_core::{
    AgentContext, AgentInfo, AgentStream, Endpoint, Halt, MiddlewareFuture, Next, RunRequest,
};

/// Runs the middleware of a request around `start`, which makes the stream of one run.
///
/// An agent that is no [`ChatAgent`](crate::ChatAgent) calls it in its [`respond`](agent_framework_core::Agent::respond). A
/// middleware can call `start` a second time, or answer without it. The stream follows the stop token of the request.
pub fn with_middleware<S>(info: &AgentInfo, request: RunRequest, start: S) -> AgentStream
where
    S: Fn(RunRequest) -> AgentStream + Send + Sync + 'static,
{
    let stop = request.stop.clone();
    let mut stream = if request.middleware.agent.is_empty() {
        start(request)
    } else {
        let info = info.clone();
        AgentStream::from_future(async move {
            let chain = request.middleware.agent.clone();
            let mut context = AgentContext::new(info, request);
            match Next::new(&chain, &Start(start)).run(&mut context).await {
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

struct Start<S>(S);

impl<S> Endpoint<AgentContext> for Start<S>
where
    S: Fn(RunRequest) -> AgentStream + Send + Sync,
{
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        context.reply = Some((self.0)(context.request.clone()));
        Box::pin(std::future::ready(Ok(())))
    }
}
