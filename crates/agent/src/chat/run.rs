//! One run: the agent middleware, and inside of it the setup and the tool loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Result};
use agent_framework_core::{
    Agent as _, AgentContext, AgentStream, Endpoint, Halt, MiddlewareFuture, Next, RunRequest,
    StopReason, StopToken,
};
use futures_util::StreamExt as _;

use super::{ChatAgent, setup};

/// Makes the stream of a run. Nothing happens before the first read.
pub(super) fn start(agent: ChatAgent, mut request: RunRequest) -> AgentStream {
    // The stream has a token of its own, and the whole run listens to it. A reader that closes the stream must not stop other work
    // under the token of the caller.
    let own = StopToken::new();
    let caller = std::mem::replace(&mut request.stop, own.clone());
    let stop = own.clone();
    let mut stream = AgentStream::generate_with(own, move |out| async move {
        let mut reply = open(&agent, request, &stop).await?;
        reply.follow(&stop);
        while let Some(update) = reply.next().await {
            out.send(update?).await;
        }
        reply.finish().await
    });
    stream.follow(&caller);
    stream
}

/// Runs the agent middleware until there is a reply. A stop ends the work of a middleware at once, but the tool loop ends in order:
/// its error has what the run had made.
async fn open(agent: &ChatAgent, request: RunRequest, stop: &StopToken) -> Result<AgentStream> {
    let mut chain = agent.0.settings.middleware.agent.clone();
    chain.extend(request.middleware.agent.iter().cloned());
    let end = RunStep {
        agent,
        is_running: AtomicBool::new(false),
    };
    let mut context = AgentContext::new(agent.info().clone(), request);
    let halt = {
        let next = Next::new(&chain, &end);
        let mut work = next.run(&mut context);
        let mut stopped = std::pin::pin!(stop.stopped());
        let mut reason = None;
        std::future::poll_fn(|task| {
            if let Poll::Ready(halt) = work.as_mut().poll(task) {
                return Poll::Ready(halt);
            }
            if reason.is_none()
                && let Poll::Ready(new) = stopped.as_mut().poll(task)
            {
                reason = Some(new);
            }
            match &reason {
                Some(reason) if !end.is_running.load(Ordering::Acquire) => {
                    Poll::Ready(Err(Halt::Fail(cancelled(reason))))
                }
                _ => Poll::Pending,
            }
        })
        .await
    };
    if let Err(Halt::Fail(error)) = halt {
        return Err(error);
    }
    // A middleware may end the run without an answer. Then the answer is empty.
    Ok(context.reply.take().unwrap_or_else(|| {
        AgentStream::from_response(AgentResponse {
            agent_id: Some(agent.info().id.to_string()),
            ..AgentResponse::default()
        })
    }))
}

/// The error of a stopped run. Its detail is the reason.
fn cancelled(reason: &StopReason) -> Error {
    let text = format!("The work was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason.clone())
}

/// The innermost step. A middleware can call it again for another try.
struct RunStep<'a> {
    agent: &'a ChatAgent,
    /// The tool loop works, and it hears of a stop itself.
    is_running: AtomicBool,
}

impl Endpoint<AgentContext> for RunStep<'_> {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            // The reply of an earlier try holds the session.
            context.reply = None;
            let (request, finish) = setup::prepare(self.agent, context.request.clone()).await?;
            let mut reply = finish.around(self.agent.0.tool_loop.run(request));
            self.is_running.store(true, Ordering::Release);
            // A middleware can try again after a refused request, so it must hear of the refusal here.
            let ready = reply.ready().await;
            self.is_running.store(false, Ordering::Release);
            ready?;
            context.reply = Some(reply);
            Ok(())
        })
    }
}
