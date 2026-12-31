//! An agent as an address that a screen can call. No part of it needs a web framework.
//!
//! - `builder` checks the settings.
//! - `request` reads the body and asks who the caller is.
//! - `frames` writes the events as server-sent events, and sends a sign of life while nothing happens.
//! - `detached` lets a run go on when its reader is gone.
//! - `turns` gives each conversation one run at a time.
//! - `route` is the way into `axum`.

mod builder;
mod detached;
mod frames;
mod request;
#[cfg(feature = "axum")]
mod route;
mod turns;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{JsonMap, Result};
use bytes::Bytes;
use http::{HeaderValue, Request, Response, StatusCode, header};

use crate::ownership;
use crate::protocol::RunInput;
use crate::run::{AgUiAgent, EventStream, RequestFacts};

pub use builder::EndpointBuilder;
use detached::DetachedRuns;
pub use frames::Frames;
pub use request::{Caller, Refusal};
use turns::DirectRuns;

/// What an endpoint runs: an agent, or a workflow.
pub trait EventSource: Send + Sync {
    /// Runs it for one request.
    fn run(&self, input: RunInput, context: RequestFacts) -> EventStream;

    /// Does it keep the conversations, so that a request without messages gets the last state?
    fn has_snapshots(&self) -> bool;

    /// Can a request name a checkpoint? Such a request has no messages, but it is more than a look at the last state.
    fn has_checkpoints(&self) -> bool {
        false
    }

    /// Finds a mistake in the program when the endpoint is built, not at the first request.
    ///
    /// # Errors
    ///
    /// The source can never serve a request in a safe way.
    fn check(&self) -> Result<()> {
        Ok(())
    }
}

impl EventSource for AgUiAgent {
    fn run(&self, input: RunInput, context: RequestFacts) -> EventStream {
        Self::run(self, input, context)
    }

    fn has_snapshots(&self) -> bool {
        self.options().has_snapshots()
    }

    fn check(&self) -> Result<()> {
        ownership::check_agent(self.agent())
    }
}

type Resolver = dyn Fn(Caller) -> BoxFuture<'static, Result<RequestFacts, Refusal>> + Send + Sync;

/// How the endpoint knows who calls.
enum Access {
    /// All callers are one person. The scope is a random text, so two endpoints with one store do not mix.
    SingleUser(String),
    Resolver(Arc<Resolver>),
}

/// An address that runs an agent and answers with the events.
///
/// With the feature `axum`, `route` gives a route for a router. In all other programs call [`handle`](Self::handle).
///
/// ```no_run
/// use agent_framework_ag_ui::{AgUiAgent, Endpoint, Refusal, RequestFacts};
/// use agent_framework_core::{Agent, types::Result};
/// use http::StatusCode;
///
/// /// A layer of the program checked the sign-in and left this.
/// #[derive(Clone)]
/// struct Person(String);
///
/// # fn example(agent: impl Agent + 'static) -> Result<Endpoint> {
/// Endpoint::builder(AgUiAgent::new(agent))
///     .scope(|caller| async move {
///         match caller.parts.extensions.get::<Person>() {
///             Some(Person(id)) => Ok(RequestFacts::scoped(id)),
///             None => Err(Refusal::new(StatusCode::UNAUTHORIZED, "Sign in first.")),
///         }
///     })
///     .build()
/// # }
/// ```
///
/// A conversation has one run at a time. The next request of the same scope and thread waits up to one minute for the run before it,
/// and then it gets a `RUN_ERROR` with the code `THREAD_BUSY`. A [detached](EndpointBuilder::detached) run does not let the next one
/// wait: it gets the status 409.
///
/// A clone is the same endpoint.
#[derive(Clone)]
pub struct Endpoint(Arc<Shared>);

struct Shared {
    source: Arc<dyn EventSource>,
    access: Access,
    default_state: JsonMap,
    keepalive: Option<Duration>,
    detached: Option<DetachedRuns>,
    direct: DirectRuns,
    max_body: usize,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Endpoint")
            .field("keepalive", &self.0.keepalive)
            .field("detached", &self.0.detached)
            .field("max_body", &self.0.max_body)
            .finish_non_exhaustive()
    }
}

impl Endpoint {
    /// Starts an endpoint. It needs [`scope`](EndpointBuilder::scope) or [`single_user`](EndpointBuilder::single_user).
    pub fn builder(source: impl EventSource + 'static) -> EndpointBuilder {
        EndpointBuilder::new(Arc::new(source))
    }

    /// Answers one request. The path and the method are the job of the program.
    ///
    /// The answer has the status 200 and a stream of events, or a refusal with a text in JSON. When the program drops the
    /// answer, the run stops, but for [detached](EndpointBuilder::detached) runs.
    pub async fn handle(&self, request: Request<Bytes>) -> Response<Frames> {
        match self.open(request).await {
            Ok(frames) => {
                let mut response = Response::new(frames);
                let headers = response.headers_mut();
                for (name, value) in [
                    (header::CONTENT_TYPE, "text/event-stream; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-cache"),
                    (header::CONNECTION, "keep-alive"),
                    // A proxy such as nginx must not collect the events.
                    (header::HeaderName::from_static("x-accel-buffering"), "no"),
                ] {
                    headers.insert(name, HeaderValue::from_static(value));
                }
                response
            }
            Err(refusal) => refusal.into_response(),
        }
    }

    async fn open(&self, request: Request<Bytes>) -> Result<Frames, Refusal> {
        let (parts, body) = request.into_parts();
        let input = request::read(&parts, &body, self.0.max_body)?;
        let (input, mut context) = self.ask_who(parts, input).await?;
        for (key, value) in &self.0.default_state {
            context
                .default_state
                .entry(key)
                .or_insert_with(|| value.clone());
        }
        tracing::debug!(messages = input.messages.len(), "an AG-UI request");
        let is_look =
            self.0.source.has_snapshots() && input.is_replay(self.0.source.has_checkpoints());
        let source = Arc::clone(&self.0.source);
        let frames = match &self.0.detached {
            Some(runs) if !is_look => {
                let slot = runs.admit(context.scope.clone(), input.thread_id.clone())?;
                runs.start(slot, source.run(input, context))
            }
            None if !is_look => Frames::direct(self.0.direct.run(source, input, context)),
            _ => Frames::direct(source.run(input, context)),
        };
        Ok(frames.keepalive(self.0.keepalive))
    }

    async fn ask_who(
        &self,
        parts: http::request::Parts,
        input: RunInput,
    ) -> Result<(RunInput, RequestFacts), Refusal> {
        let resolver = match &self.0.access {
            Access::SingleUser(scope) => return Ok((input, RequestFacts::scoped(scope))),
            Access::Resolver(resolver) => resolver,
        };
        let input = Arc::new(input);
        let caller = Caller {
            parts,
            input: Arc::clone(&input),
        };
        let context = resolver(caller).await?;
        // Without a scope two people with the same thread id would read each other.
        let is_known =
            |scope: &Option<String>| scope.as_ref().is_some_and(|scope| !scope.is_empty());
        if !is_known(&context.scope) || !is_known(&context.approval_scope) {
            tracing::error!(
                "the function `scope` of an AG-UI endpoint must give a scope that is not empty"
            );
            return Err(Refusal::internal());
        }
        Ok((Arc::unwrap_or_clone(input), context))
    }
}

/// A thread has one run at a time.
const BUSY: &str = "An AG-UI run is already active for this scoped thread.";
/// A text for the caller when something in the server failed. The reason is only in the log.
const INTERNAL: &str = "An internal error has occurred.";

impl Refusal {
    fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL)
    }
}
