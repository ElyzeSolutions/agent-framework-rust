//! One run: the agent middleware, and inside of it the setup and the tool loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Result};
use agent_framework_core::{
    Agent as _, AgentContext, AgentStream, Endpoint, MiddlewareFuture, RunRequest, StopReason,
    StopToken,
};
use agent_framework_engine::{is_stopped_by_person, run_middleware};
use futures_util::StreamExt as _;

use super::stopped::{LastTry, LeftBefore, Reader};
use super::{ChatAgent, setup};

/// Makes the stream of a run. Nothing happens before the first read.
pub(super) fn start(agent: ChatAgent, mut request: RunRequest) -> AgentStream {
    // The stream has a token of its own, and the whole run listens to it. A reader that closes the stream must not stop other work
    // under the token of the caller.
    let own = StopToken::new();
    let caller = std::mem::replace(&mut request.stop, own.clone());
    let stop = own.clone();
    let mut stream = AgentStream::generate_with(own, move |out| async move {
        let last = LastTry::default();
        let reader = Reader::new(last.clone());
        let end = async {
            let mut reply = open(&agent, request, &stop, &last).await?;
            reply.follow(&stop);
            // Declared behind the reply, so it is dropped before it.
            let _left = LeftBefore(&last);
            loop {
                match reply.next().await {
                    Some(update) => out.send(update?).await,
                    None => return reply.finish().await,
                }
            }
        };
        let end = end.await;
        reader.end(end.is_err() && is_stopped_by_person(&stop));
        end
    });
    stream.follow(&caller);
    stream
}

/// Runs the agent middleware until there is a reply. A stop ends the work of a middleware at once, but the tool loop ends in order:
/// its error has what the run had made.
async fn open(
    agent: &ChatAgent,
    request: RunRequest,
    stop: &StopToken,
    last: &LastTry,
) -> Result<AgentStream> {
    mark_feature_used(features::AGENT);
    let mut chain = agent.0.settings.middleware.agent.clone();
    chain.extend(request.middleware.agent.iter().cloned());
    let end = RunStep {
        agent,
        last,
        is_running: AtomicBool::new(false),
    };
    let mut context = AgentContext::new(agent.info().clone(), request);
    if !chain.is_empty() {
        context.tools = agent.tools();
    }
    let reply = {
        let mut work = std::pin::pin!(run_middleware(&chain, &end, &mut context));
        let _left = LeftBefore(last);
        let mut stopped = std::pin::pin!(stop.stopped());
        let mut reason = None;
        std::future::poll_fn(|task| {
            if let Poll::Ready(reply) = work.as_mut().poll(task) {
                return Poll::Ready(reply);
            }
            if reason.is_none()
                && let Poll::Ready(new) = stopped.as_mut().poll(task)
            {
                reason = Some(new);
            }
            match &reason {
                Some(reason) if !end.is_running.load(Ordering::Acquire) => {
                    Poll::Ready(Err(cancelled(reason)))
                }
                _ => Poll::Pending,
            }
        })
        .await?
    };
    // A middleware may end the run without an answer. Then the answer is empty.
    Ok(reply.unwrap_or_else(|| {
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
    last: &'a LastTry,
    /// The tool loop works, and it hears of a stop itself.
    is_running: AtomicBool,
}

impl Endpoint<AgentContext> for RunStep<'_> {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            // The reply of an earlier try holds the session.
            context.reply = None;
            self.last.forget();
            let mut request = context.request.clone();
            let mut span = setup::span(self.agent, &mut request);
            let prepared = span.prepare(setup::prepare(self.agent, request, self.last));
            // After an error the caller can send the question again.
            let (request, finish) = prepared.await.inspect_err(|_| self.last.forget())?;
            let mut reply = span.around(|| finish.around(self.agent.0.tool_loop.run(request)));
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
