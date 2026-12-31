//! The server side of the protocol. It is the same for an agent and for a workflow.

mod check;
pub(crate) mod create;
mod exchange;
mod items;
mod job;
mod orphan;
mod read;
mod records;
mod refusal;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{BoxFuture, StopToken};
use agent_framework_foundry::toolbox::{ConsentOrigins, ToolboxSet};
use agent_framework_foundry_hosting::{
    ErrorSource, HostConfig, LiveConfig, OpenTurns, RequestContext, RequestScope, headers,
};
use agent_framework_hosting::Turns;
use agent_framework_hosting::web::WebLimits;
use axum::Router;
use axum::response::Response;
use axum::routing::{get, post};
use http::{HeaderName, HeaderValue};

pub(crate) use exchange::{Exchange, Sink};
pub(crate) use refusal::Refusal;

use crate::answer::End;
use crate::failure::Result;
use crate::output::Output;
use crate::store::{ResponseOwner, ResponseStore};
use records::Records;

/// What runs behind the server.
pub(crate) trait Handler: Send + Sync {
    /// Looks at a body before anything starts. It is not checked yet.
    fn check(&self, body: &JsonMap) -> std::result::Result<(), Refusal>;

    /// True when an answer in the background can go on after a restart.
    fn can_resume(&self) -> bool;

    /// Writes one answer and says how it ends. Both come back also when the exchange stops, because the state must be saved.
    fn turn<'a>(
        &'a self,
        exchange: &'a Exchange,
        output: &'a mut Output,
        sink: &'a Sink,
    ) -> BoxFuture<'a, Result<End>>;
}

/// What the program chose for the server.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub(crate) limits: WebLimits,
    pub(crate) telemetry: Telemetry,
    pub(crate) consents: ConsentOrigins,
    pub(crate) toolboxes: ToolboxSet,
    /// How many items before the input the model sees.
    pub(crate) history: usize,
    /// How long answers can finish when the server ends.
    pub(crate) grace: Duration,
    /// How long a stream can be silent before the caller gets a comment.
    pub(crate) silence: Option<Duration>,
}

/// What all requests share.
pub(crate) struct Server {
    pub(crate) config: LiveConfig,
    pub(crate) handler: Arc<dyn Handler>,
    pub(crate) store: Arc<dyn ResponseStore>,
    pub(crate) settings: Settings,
    /// The server takes no new answers.
    pub(crate) stopping: StopToken,
    pub(crate) records: Arc<Records>,
    pub(crate) open: OpenTurns,
    /// The conversations with a turn, by user. One conversation has one turn at a time.
    pub(crate) turns: Turns<(String, String)>,
}

/// The routes below a prefix, for example `/v1`.
pub(crate) fn routes(server: Arc<Server>, prefix: &str) -> Router {
    let prefix = prefix.trim_matches('/');
    let start = if prefix.is_empty() {
        String::new()
    } else {
        format!("/{prefix}")
    };
    Router::new()
        .route(&format!("{start}/responses"), post(create::create))
        .route(
            &format!("{start}/responses/{{id}}"),
            get(read::read).delete(read::delete),
        )
        .route(
            &format!("{start}/responses/{{id}}/cancel"),
            post(read::cancel),
        )
        .route(
            &format!("{start}/responses/{{id}}/input_items"),
            get(read::input_items),
        )
        .with_state(server)
}

/// Who asks. In the service both ids are there, or nobody gets a stored answer.
struct Caller {
    context: RequestContext,
    owner: ResponseOwner,
}

impl Caller {
    fn of(parts: &http::request::Parts) -> std::result::Result<Self, Refusal> {
        let context = agent_framework_foundry_hosting::request_context(parts)?;
        let owner = ResponseOwner::new(context.user_id.clone(), context.call_id.clone());
        Ok(Self { context, owner })
    }
}

impl Server {
    /// The same for a request that reads or changes a stored answer. Without a user, all people would share the answers.
    fn known_caller(&self, parts: &http::request::Parts) -> std::result::Result<Caller, Refusal> {
        let caller = Caller::of(parts)?;
        let is_named = |user: &Arc<str>| !user.trim().is_empty();
        if self.config.now().is_hosted && !caller.context.user_id.as_ref().is_some_and(is_named) {
            tracing::error!("a request of the service has no user");
            return Err(Refusal::broken(ErrorSource::Platform));
        }
        Ok(caller)
    }

    /// Each answer names the sandbox.
    fn finish(
        &self,
        session: Option<&str>,
        context_id: &str,
        answer: std::result::Result<Response, Refusal>,
    ) -> Response {
        let mut response = answer.unwrap_or_else(|refusal| refusal.to_response(context_id));
        let config = self.config.now();
        let session = session.unwrap_or(&config.session_id);
        if !session.is_empty()
            && let Ok(value) = HeaderValue::from_str(session)
        {
            let name = HeaderName::from_static(headers::SESSION_ID);
            response.headers_mut().insert(name, value);
        }
        response
    }
}

/// The owner of saved sessions. On your own machine a named user still has sessions of their own.
fn owner_scope(
    config: &HostConfig,
    context: &RequestContext,
    scope: Option<&RequestScope>,
) -> Option<RequestScope> {
    if config.is_hosted {
        return scope.cloned();
    }
    context.user_id.as_ref()?;
    let context = RequestContext {
        session_id: Some("local".into()),
        ..context.clone()
    };
    RequestScope::new(config, &context, None).ok()
}
