//! One run: the agent middleware, and inside of it the setup and the tool loop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{AgentResponse, Result};
use agent_framework_core::{
    Agent as _, AgentContext, AgentStream, Endpoint, Halt, MiddlewareFuture, Next, RunRequest,
    StopToken,
};
use agent_framework_engine::{is_stopped_by_person, run_until_stopped};
use futures_util::StreamExt as _;

use super::stopped::{LastTry, LeftBefore, Reader};
use super::{ChatAgent, KeptQuestion, OwnKeys, setup};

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
        agent: agent.clone(),
        last: last.clone(),
        is_running: Arc::default(),
    };
    let mut context = AgentContext::new(agent.info().clone(), request);
    if !chain.is_empty() {
        context.tools = agent.tools();
    }
    // A loop around the run needs the providers for its end, and it must not touch the approvals.
    let approvals = chain.iter().flat_map(|one| one.session_keys());
    let keys = OwnKeys::new(agent.session_keys()).with_approvals(approvals);
    let about = context.metadata.typed_mut();
    about.insert(agent.providers().clone());
    about.insert(keys);
    about.insert(KeptQuestion::new(last.clone()));
    let next = Next::new(&chain, &end);
    let ended = {
        let mut work = std::pin::pin!(run_until_stopped(&next, &mut context, stop));
        // Declared behind the work, so it is dropped before it.
        let _left = LeftBefore(last);
        work.as_mut().await
    };
    match ended {
        Ok(()) | Err(Halt::Stop) => {}
        Err(Halt::Fail(error)) => return Err(error),
    }
    // A middleware may end the run without an answer. Then the answer is empty.
    Ok(context.reply.unwrap_or_else(|| {
        AgentStream::from_response(AgentResponse {
            agent_id: Some(agent.info().id.to_string()),
            ..AgentResponse::default()
        })
    }))
}

/// The innermost step. A middleware can call it again for another try.
#[derive(Clone)]
struct RunStep {
    agent: ChatAgent,
    last: LastTry,
    /// The tool loop works, and it hears of a stop itself. A copy in the stream of a middleware says it for this one too.
    is_running: Arc<AtomicBool>,
}

/// Says that the tool loop works, until it is dropped.
struct Running<'a>(&'a AtomicBool);

impl<'a> Running<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::Release);
        Self(flag)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Endpoint<AgentContext> for RunStep {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            // The reply of an earlier try holds the session.
            context.reply = None;
            self.last.forget();
            let mut request = context.request.clone();
            let mut span = setup::span(&self.agent, &mut request);
            let prepared = span.prepare(setup::prepare(&self.agent, request, &self.last));
            // After an error the caller can send the question again.
            let (tool_loop, request, finish) =
                prepared.await.inspect_err(|_| self.last.forget())?;
            let mut reply = span.around(|| finish.around(tool_loop.run(request)));
            let running = Running::new(&self.is_running);
            // A middleware can try again after a refused request, so it must hear of the refusal here.
            reply.ready().await?;
            drop(running);
            context.reply = Some(reply);
            Ok(())
        })
    }

    fn shared(&self) -> Option<Arc<dyn Endpoint<AgentContext>>> {
        Some(Arc::new(self.clone()))
    }

    fn hears_stop(&self) -> bool {
        self.is_running.load(Ordering::Acquire)
    }
}
