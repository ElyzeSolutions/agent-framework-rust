//! Runs a chain of middleware around a run or around a model call, and gives its reply.

use std::sync::Arc;
use std::task::Poll;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    AgentContext, AgentStream, ChatContext, ChatStream, Endpoint, Halt, Middleware, Next, Stage,
    StopReason, StopToken,
};

/// A stage whose middleware leaves a reply in the context: a run or a model call.
pub trait Replies: Stage<Halt = Halt> {
    /// The reply.
    type Reply;

    /// Takes the reply out of the context.
    fn take_reply(&mut self) -> Option<Self::Reply>;
}

impl Replies for AgentContext {
    type Reply = AgentStream;

    fn take_reply(&mut self) -> Option<AgentStream> {
        self.reply.take()
    }
}

impl Replies for ChatContext {
    type Reply = ChatStream;

    fn take_reply(&mut self) -> Option<ChatStream> {
        self.reply.take()
    }
}

/// Runs the middleware from the first one to the last one, and then `end`. The first one is the outermost one.
///
/// The reply is the one that the context has at the end, also when a middleware stopped the chain. `None`: nobody made one. The
/// stream is open and not read, so live text stays live.
///
/// # Errors
///
/// A middleware or `end` failed.
pub async fn run_middleware<C: Replies>(
    chain: &[Arc<dyn Middleware<C>>],
    end: &dyn Endpoint<C>,
    context: &mut C,
) -> Result<Option<C::Reply>> {
    match Next::new(chain, end).run(context).await {
        Ok(()) | Err(Halt::Stop) => Ok(context.take_reply()),
        Err(Halt::Fail(error)) => Err(error),
    }
}

/// Runs the rest of a chain until it ends or until somebody stops the work.
///
/// A stop ends the wait of a middleware at once. But a stage that works ends in order: its error has what it had made, see
/// [`Endpoint::hears_stop`].
///
/// # Errors
///
/// A middleware ended the chain early, the stage failed, or the work was stopped.
pub async fn run_until_stopped<C: Stage<Halt = Halt>>(
    next: &Next<'_, C>,
    context: &mut C,
    stop: &StopToken,
) -> Result<(), Halt> {
    let mut work = next.run(context);
    let mut stopped = std::pin::pin!(stop.stopped());
    let mut reason = None;
    std::future::poll_fn(|task| {
        if let Poll::Ready(end) = work.as_mut().poll(task) {
            return Poll::Ready(end);
        }
        if reason.is_none()
            && let Poll::Ready(new) = stopped.as_mut().poll(task)
        {
            reason = Some(new);
        }
        match &reason {
            Some(reason) if !next.hears_stop() => Poll::Ready(Err(Halt::Fail(cancelled(reason)))),
            _ => Poll::Pending,
        }
    })
    .await
}

/// The error of work that somebody stopped. Its detail is the reason.
fn cancelled(reason: &StopReason) -> Error {
    let text = format!("The work was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason.clone())
}
