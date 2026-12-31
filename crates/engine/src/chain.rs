//! Runs a chain of middleware around a run or around a model call, and gives its reply.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{
    AgentContext, AgentStream, ChatContext, ChatStream, Endpoint, Halt, Middleware, Next, Stage,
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
