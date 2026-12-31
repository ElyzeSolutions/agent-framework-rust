//! Middleware from a function.

use super::{Middleware, MiddlewareFuture, Next, Stage};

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

/// Makes a middleware of a closure. It can keep values of the program. For one that keeps nothing, [`from_async_fn`] is shorter.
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

/// An async function that is a middleware, see [`from_async_fn`]. Each function of this form has it.
pub trait AsyncMiddleware<'a, C: Stage + 'a>: Fn(&'a mut C, Next<'a, C>) -> Self::Work {
    /// The work of one call.
    type Work: Future<Output = Result<(), C::Halt>> + Send + 'a;
}

impl<'a, C, F, W> AsyncMiddleware<'a, C> for F
where
    C: Stage + 'a,
    F: Fn(&'a mut C, Next<'a, C>) -> W,
    W: Future<Output = Result<(), C::Halt>> + Send + 'a,
{
    type Work = W;
}

struct FromAsyncFn<F>(F);

impl<C, F> Middleware<C> for FromAsyncFn<F>
where
    C: Stage + 'static,
    F: for<'a> AsyncMiddleware<'a, C> + Send + Sync,
{
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
        Box::pin((self.0)(context, next))
    }
}

/// Makes a middleware of an async function.
///
/// ```
/// use agent_framework_core::{Next, ToolCall, ToolError, from_async_fn};
///
/// async fn time(call: &mut ToolCall, next: Next<'_, ToolCall>) -> Result<(), ToolError> {
///     let start = std::time::Instant::now();
///     let result = next.run(call).await;
///     println!("{} took {:?}", call.tool().name(), start.elapsed());
///     result
/// }
///
/// let timer = from_async_fn(time);
/// ```
///
/// Rust does not yet let an async closure keep a value and be called again while an older call runs. For that, use [`from_fn`] or a type
/// with [`Middleware`].
pub fn from_async_fn<C, F>(run: F) -> impl Middleware<C>
where
    C: Stage + 'static,
    F: for<'a> AsyncMiddleware<'a, C> + Send + Sync,
{
    FromAsyncFn(run)
}
