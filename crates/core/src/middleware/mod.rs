//! Code around a run, around each model call, and around each tool call.
//!
//! There is one trait for all three places. The type of the context says where a middleware belongs, so the compiler refuses a
//! chat middleware in the place of a tool middleware.

mod agent;
mod chat;
mod gate;
mod set;
mod tool;

use std::sync::Arc;

use agent_framework_types::Error;

pub use agent::AgentContext;
pub use chat::ChatContext;
pub use gate::{GateAnswer, ToolGate};
pub use set::MiddlewareSet;
pub use tool::{HiddenArguments, ToolCall};

use crate::{BoxFuture, Session};

/// How a middleware around a run or around a model call ends the work early.
///
/// `?` after `next.run(..)` gives the signal to the outer middleware, so their code after `next.run(..)` does not run either.
#[derive(Debug)]
pub enum Halt {
    /// A good end. The caller gets the reply that is in the context.
    Stop,
    /// A failure. The caller gets the error, and no tool of the answer starts.
    Fail(Error),
}

impl From<Error> for Halt {
    fn from(error: Error) -> Self {
        Self::Fail(error)
    }
}

/// A place for middleware: a run, a model call or a tool call.
pub trait Stage: Send {
    /// How the work can end early.
    type Halt: Send;
}

/// What a middleware returns.
pub type MiddlewareFuture<'a, C> = BoxFuture<'a, Result<(), <C as Stage>::Halt>>;

/// Code around one stage.
///
/// ```
/// use agent_framework_core::{ChatContext, Middleware, MiddlewareFuture, Next};
///
/// struct Cheap;
///
/// impl Middleware<ChatContext> for Cheap {
///     fn handle<'a>(
///         &'a self,
///         context: &'a mut ChatContext,
///         next: Next<'a, ChatContext>,
///     ) -> MiddlewareFuture<'a, ChatContext> {
///         Box::pin(async move {
///             context.request.options.max_tokens = Some(500);
///             next.run(context).await
///         })
///     }
/// }
/// ```
pub trait Middleware<C: Stage>: Send + Sync {
    /// Runs around the stage. Call `next.run(context)` one time, not at all to answer in its place, or again for another try.
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C>;

    /// The keys of a session that belong to this middleware alone, for example the ones of its approvals. An agent inside of a tool
    /// never sees them, also when it shares the session.
    fn session_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// True when nothing is lost without this middleware, because it only watches for a host. An agent whose model and tools run in another
    /// place leaves it out and says nothing. For all other middleware it writes a warning.
    fn is_optional(&self) -> bool {
        false
    }

    /// A person said no to these requests of the session. A middleware that keeps something for a request can remove it.
    fn on_rejected(&self, _session: &Session, _request_ids: &[&str]) {}
}

/// The innermost step of a chain. The framework implements it.
pub trait Endpoint<C: Stage>: Send + Sync {
    /// Does the work.
    fn call<'a>(&'a self, context: &'a mut C) -> MiddlewareFuture<'a, C>;

    /// The same step as a value that lives on its own, see [`Next::detach`]. `None`: this step works only in its place.
    fn shared(&self) -> Option<Arc<dyn Endpoint<C>>> {
        None
    }

    /// True while the step works and ends in order by itself after a stop. Then nobody may drop it because of the stop.
    fn hears_stop(&self) -> bool {
        false
    }
}

/// The rest of a chain.
pub struct Next<'a, C> {
    rest: &'a [Arc<dyn Middleware<C>>],
    end: &'a dyn Endpoint<C>,
}

/// The rest of a chain, for a middleware that runs it several times inside the stream that it gives back.
pub struct DetachedNext<C> {
    rest: Vec<Arc<dyn Middleware<C>>>,
    end: Arc<dyn Endpoint<C>>,
}

impl<'a, C: Stage> Next<'a, C> {
    /// Starts a chain.
    #[must_use]
    pub fn new(chain: &'a [Arc<dyn Middleware<C>>], end: &'a dyn Endpoint<C>) -> Self {
        Self { rest: chain, end }
    }

    /// Runs the rest of the chain and the stage. A second call runs both again.
    pub fn run<'b>(&'b self, context: &'b mut C) -> MiddlewareFuture<'b, C> {
        let Some((first, rest)) = self.rest.split_first() else {
            return self.end.call(context);
        };
        let next = Next {
            rest,
            end: self.end,
        };
        first.handle(context, next)
    }

    /// Takes the rest of the chain out of this call, so that a stream can own it. `None`: the stage does not allow it.
    #[must_use]
    pub fn detach(&self) -> Option<DetachedNext<C>> {
        Some(DetachedNext {
            rest: self.rest.to_vec(),
            end: self.end.shared()?,
        })
    }

    /// True while the stage works and ends in order by itself after a stop.
    #[must_use]
    pub fn hears_stop(&self) -> bool {
        self.end.hears_stop()
    }
}

impl<C: Stage> DetachedNext<C> {
    /// The rest of the chain, as the middleware got it.
    #[must_use]
    pub fn next(&self) -> Next<'_, C> {
        Next::new(&self.rest, &*self.end)
    }
}

struct FromFn<F>(F);

impl<C, F> Middleware<C> for FromFn<F>
where
    C: Stage,
    F: for<'a> Fn(&'a mut C, Next<'a, C>) -> MiddlewareFuture<'a, C> + Send + Sync,
{
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
        (self.0)(context, next)
    }
}

/// Makes a middleware of a function.
///
/// ```
/// use agent_framework_core::{ToolCall, from_fn};
///
/// let timer = from_fn(|call: &mut ToolCall, next| {
///     Box::pin(async move {
///         let start = std::time::Instant::now();
///         let result = next.run(call).await;
///         println!("{} took {:?}", call.tool().name(), start.elapsed());
///         result
///     })
/// });
/// ```
pub fn from_fn<C, F>(run: F) -> impl Middleware<C>
where
    C: Stage,
    F: for<'a> Fn(&'a mut C, Next<'a, C>) -> MiddlewareFuture<'a, C> + Send + Sync,
{
    FromFn(run)
}
