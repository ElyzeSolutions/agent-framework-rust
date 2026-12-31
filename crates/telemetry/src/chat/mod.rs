//! The layer around the client of a model.

mod call;

use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, StopToken, Tool,
};
use futures_util::StreamExt as _;

use call::ChatCall;

/// A client that tells about each request: a span `chat {model}`, the time and the tokens. With [`Telemetry::is_sensitive`] also the
/// messages and the instructions.
///
/// The span starts at the first read of the stream, and it is active only while the stream works, not between two reads. It ends when
/// the stream ends, with an answer, an error, a close or a drop. The answer, the error and the order of the parts stay the same.
///
/// Put it directly around the client of the provider. One around another tells only one time.
#[derive(Clone)]
pub struct ObservedClient {
    next: Arc<dyn ChatClient>,
}

/// Says that a request has a span already.
#[derive(Clone)]
struct Observed;

impl ObservedClient {
    /// Tells about this client.
    pub fn new(next: impl ChatClient + 'static) -> Self {
        Self::from_shared(Arc::new(next))
    }

    /// The same for a client that others use too.
    #[must_use]
    pub fn from_shared(next: Arc<dyn ChatClient>) -> Self {
        Self { next }
    }
}

impl ChatClient for ObservedClient {
    fn info(&self) -> &ClientInfo {
        self.next.info()
    }

    fn respond(&self, mut request: ChatRequest) -> ChatStream {
        let telemetry = Telemetry::of(&request.call.values);
        if !telemetry.is_on() || request.call.values.get::<Observed>().is_some() {
            return self.next.respond(request);
        }
        let telemetry = telemetry.clone();
        request.call.values = std::mem::take(&mut request.call.values).with(Observed);
        let next = Arc::clone(&self.next);
        let stop = StopToken::new();
        let outer = stop.clone();
        ChatStream::generate_with(stop, |out| async move {
            // The first value is the last one that is dropped, so the span ends after the ones inside.
            let mut call = ChatCall::start(&telemetry, next.info(), &request);
            let span = call.span().clone();
            let inner = span.in_scope(|| next.respond(request));
            let mut inner = inner.scope(move || span.clone().entered());
            inner.follow(&outer);
            while let Some(update) = inner.next().await {
                // The error comes again at the end.
                let Ok(update) = update else { break };
                call.update(&update);
                out.send(update).await;
            }
            let end = inner.finish().await;
            call.end(&end);
            end
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.next.close()
    }

    fn web_search_tool(&self) -> Option<Tool> {
        self.next.web_search_tool()
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        self.next.shell_tool(tool)
    }
}
