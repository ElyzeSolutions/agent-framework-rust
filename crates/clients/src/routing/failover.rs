//! Another client takes over after a failure.

use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Emitter, StopToken,
};

use super::replay::{did_not_run, has_service_tools};
use super::{Attempt, OrderedRouter, Router, RoutingContext};

/// Asks its [`Router`] for another client when a client fails.
///
/// This works only until the reader has the first update. After it, a failure goes to the reader, because nobody can take back a
/// text. A stop of the caller never leads to another try.
///
/// A service can finish its work before its answer gets lost. Then another try can cost the tokens a second time. When the request
/// has a tool that the service runs, for example a web search, such a failure goes to the reader. Another try follows only when the
/// error says that the service did not work on the request. See [`repeat_service_tools`](Self::repeat_service_tools).
///
/// ```no_run
/// # use std::sync::Arc;
/// # use agent_framework_core::{ChatClient, types::Result};
/// use agent_framework_clients::FailoverClient;
///
/// # fn build(main: Arc<dyn ChatClient>, reserve: Arc<dyn ChatClient>) -> Result<FailoverClient> {
/// FailoverClient::ordered([main, reserve])
/// # }
/// ```
pub struct FailoverClient {
    router: Arc<dyn Router>,
    info: ClientInfo,
    max_attempts: Option<NonZeroU32>,
    repeats_tools: bool,
}

impl FailoverClient {
    /// A client with this router.
    ///
    /// Without [`max_attempts`](Self::max_attempts), only the router ends the tries: its `select` or its `finished` must return an
    /// error at some time. `info` is as in [`RoutingClient::new`](super::RoutingClient::new).
    pub fn new(router: impl Router + 'static, info: ClientInfo) -> Self {
        Self {
            router: Arc::new(router),
            info,
            max_attempts: None,
            repeats_tools: false,
        }
    }

    /// Tries these clients in their order, each one time.
    ///
    /// # Errors
    ///
    /// There is no client, or the clients cannot work as one: see [`ClientInfo::common`].
    pub fn ordered(clients: impl IntoIterator<Item = Arc<dyn ChatClient>>) -> Result<Self> {
        let router = OrderedRouter::new(clients)?;
        let info = ClientInfo::common(router.clients().iter().map(ChatClient::info))?;
        Ok(Self::new(router, info))
    }

    /// Sets the most tries of one request.
    #[must_use]
    pub const fn max_attempts(mut self, limit: NonZeroU32) -> Self {
        self.max_attempts = Some(limit);
        self
    }

    /// Allows another try also when a tool of the service can have run already. Use it when a second run does no harm.
    #[must_use]
    pub const fn repeat_service_tools(mut self) -> Self {
        self.repeats_tools = true;
        self
    }
}

impl fmt::Debug for FailoverClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FailoverClient")
            .field("info", &self.info)
            .field("max_attempts", &self.max_attempts)
            .field("repeats_tools", &self.repeats_tools)
            .finish_non_exhaustive()
    }
}

impl ChatClient for FailoverClient {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let stops = Stops {
            stream: StopToken::new(),
            caller: request.call.stop.clone(),
        };
        let run = Run {
            router: Arc::clone(&self.router),
            context: RoutingContext::new(request),
            stops: stops.clone(),
            limit: self.max_attempts,
            repeats_tools: self.repeats_tools,
        };
        let mut stream = ChatStream::generate_with(stops.stream, |out| run.answer(out));
        stream.follow(&stops.caller);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.router.close()
    }
}

/// The reader can close the stream, and the caller can stop the run.
#[derive(Clone)]
struct Stops {
    stream: StopToken,
    caller: StopToken,
}

impl Stops {
    fn stopped(&self) -> bool {
        self.stream.is_stopped() || self.caller.is_stopped()
    }

    /// The failure as an error of a stopped request, when somebody stopped it.
    fn or_cancelled(&self, error: Error) -> Error {
        let reason = self.stream.reason().or_else(|| self.caller.reason());
        match reason {
            Some(reason) if error.kind() != ErrorKind::Cancelled => {
                let text = format!("The work was stopped: {}.", reason.as_str());
                Error::new(ErrorKind::Cancelled, text)
                    .with_source(error)
                    .with_detail(reason)
            }
            _ => error,
        }
    }
}

struct Run {
    router: Arc<dyn Router>,
    context: RoutingContext,
    stops: Stops,
    limit: Option<NonZeroU32>,
    repeats_tools: bool,
}

impl Run {
    /// A tool of the service can have run before this failure. Nobody knows, so nobody may start it again.
    fn can_have_run_tools(&self, error: &Error) -> bool {
        let options = &self.context.request.options;
        !self.repeats_tools && !did_not_run(error) && has_service_tools(options)
    }

    async fn answer(mut self, out: Emitter<ChatResponseUpdate>) -> Result<ChatResponse> {
        loop {
            let select = self.router.select(&mut self.context);
            let client = self.stops.stream.guard(select).await?;
            let mut stream = client.respond(self.context.request.clone());
            stream.follow(&self.stops.caller);
            stream.follow(&self.stops.stream);

            let mut watch = Watch::default();
            let end = read(stream, &out, &mut watch).await;
            let attempt = Attempt {
                client,
                error: end.as_ref().err().cloned(),
                duration: watch.active,
                time_to_first_update: watch.first,
            };
            let count = u32::try_from(self.context.attempts.len()).unwrap_or(u32::MAX);
            let is_last = attempt.is_complete()
                || attempt.has_output()
                || self.stops.stopped()
                || end
                    .as_ref()
                    .is_err_and(|error| self.can_have_run_tools(error))
                || self.limit.is_some_and(|limit| count + 1 >= limit.get());
            // Not under the guard: a router must see the end also after a stop.
            self.router
                .finished(&mut self.context, &attempt, is_last)
                .await?;
            match end {
                Ok(response) => return Ok(response),
                Err(error) if is_last => return Err(self.stops.or_cancelled(error)),
                Err(error) => {
                    tracing::warn!(kind = ?error.kind(), attempt = count + 1, "A model client failed. Another try follows.");
                    self.context.attempts.push(attempt);
                }
            }
            // A client that fails at once must not keep the thread for itself.
            pause().await;
        }
    }
}

/// How long the client works, without the time of the reader.
#[derive(Default)]
struct Watch {
    active: Duration,
    first: Option<Duration>,
}

async fn read(
    mut stream: ChatStream,
    out: &Emitter<ChatResponseUpdate>,
    watch: &mut Watch,
) -> Result<ChatResponse> {
    loop {
        let start = Instant::now();
        let update = stream.next().await;
        watch.active += start.elapsed();
        let Some(update) = update else {
            return stream.finish().await;
        };
        let update = update?;
        watch.first.get_or_insert(watch.active);
        out.send(update).await;
    }
}

/// Lets other work of the same thread run one time.
async fn pause() {
    let mut has_paused = false;
    std::future::poll_fn(|context| {
        if has_paused {
            return Poll::Ready(());
        }
        has_paused = true;
        context.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}
