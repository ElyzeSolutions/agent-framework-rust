//! Chooses the client of a request.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo};

use super::Attempt;

/// One request on its way to a client.
#[derive(Debug)]
#[non_exhaustive]
pub struct RoutingContext {
    /// The request. A change counts for this request and all its tries, and the caller does not see it.
    pub request: ChatRequest,
    /// The tries that failed so far, the first one first. Only a [`FailoverClient`](super::FailoverClient) has some.
    pub attempts: Vec<Attempt>,
}

impl RoutingContext {
    /// The start of a request.
    #[must_use]
    pub const fn new(request: ChatRequest) -> Self {
        Self {
            request,
            attempts: Vec::new(),
        }
    }
}

/// Chooses the client of a request.
pub trait Router: Send + Sync {
    /// Chooses the client. An error goes to the caller, and no client gets the request.
    ///
    /// For options of one client, put them around the client with [`ChatLayers::configure`](crate::ChatLayers): a change of the
    /// request here also reaches a client that takes over later.
    fn select<'a>(
        &'a self,
        context: &'a mut RoutingContext,
    ) -> BoxFuture<'a, Result<Arc<dyn ChatClient>>>;

    /// Sees the end of each try of a [`FailoverClient`](super::FailoverClient), good or bad.
    ///
    /// `is_last` is false when another `select` follows. An error ends the request with this error. A dropped stream has no end that
    /// somebody could see here; [`ChatStream::close`] has one.
    fn finished<'a>(
        &'a self,
        context: &'a mut RoutingContext,
        attempt: &'a Attempt,
        is_last: bool,
    ) -> BoxFuture<'a, Result<()>> {
        let _ = (context, attempt, is_last);
        Box::pin(std::future::ready(Ok(())))
    }

    /// Closes what the router owns.
    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

struct RouterFn<F>(F);

impl<F> Router for RouterFn<F>
where
    F: for<'a> Fn(&'a mut RoutingContext) -> BoxFuture<'a, Result<Arc<dyn ChatClient>>>
        + Send
        + Sync,
{
    fn select<'a>(
        &'a self,
        context: &'a mut RoutingContext,
    ) -> BoxFuture<'a, Result<Arc<dyn ChatClient>>> {
        (self.0)(context)
    }
}

/// Makes a router of a function.
pub fn router_fn<F>(select: F) -> impl Router
where
    F: for<'a> Fn(&'a mut RoutingContext) -> BoxFuture<'a, Result<Arc<dyn ChatClient>>>
        + Send
        + Sync,
{
    RouterFn(select)
}

/// Gives each request to the client that its [`Router`] chooses. A failure goes to the caller.
pub struct RoutingClient {
    router: Arc<dyn Router>,
    info: ClientInfo,
}

impl RoutingClient {
    /// A client with this router.
    ///
    /// `info` tells the run about all clients behind the router. [`shared_info`](super::shared_info) makes it from them.
    pub fn new(router: impl Router + 'static, info: ClientInfo) -> Self {
        Self {
            router: Arc::new(router),
            info,
        }
    }
}

impl fmt::Debug for RoutingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoutingClient")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl ChatClient for RoutingClient {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let router = Arc::clone(&self.router);
        let caller = request.call.stop.clone();
        let mut stream = ChatStream::from_future(async move {
            let mut context = RoutingContext::new(request);
            let client = router.select(&mut context).await?;
            Ok(client.respond(context.request))
        });
        stream.follow(&caller);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.router.close()
    }
}
