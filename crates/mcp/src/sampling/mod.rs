//! A server asks for a message of a model.
//!
//! A server is a stranger. So the program must say yes to each request, and the answer without its function is no.

mod convert;

pub use convert::message_blocks;

use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::JsonMap;
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ChatClient, ChatRequest};

use crate::McpError;

/// The code of JSON-RPC for a request that the program does not accept.
const INVALID_REQUEST: i64 = -32600;
/// The code of JSON-RPC for a failure in this program.
const INTERNAL_ERROR: i64 = -32603;

/// Says whether a request of a server may go to the model.
pub trait SamplingApproval: Send + Sync {
    /// Looks at the request, as JSON of the protocol. An error is a no.
    fn approve<'a>(&'a self, request: &'a JsonMap) -> BoxFuture<'a, Result<bool>>;
}

impl<F: Fn(&JsonMap) -> bool + Send + Sync> SamplingApproval for F {
    fn approve<'a>(&'a self, request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(Ok(self(request))))
    }
}

/// Lets a server ask for messages of a model.
#[derive(Clone)]
pub struct Sampling {
    client: Arc<dyn ChatClient>,
    approval: Option<Arc<dyn SamplingApproval>>,
    max_tokens: Option<NonZeroU32>,
    max_requests: Option<NonZeroU32>,
}

impl Sampling {
    /// Uses this client. Until [`Sampling::approve_with`] sets an approval, each request is refused.
    #[must_use]
    pub fn new(client: Arc<dyn ChatClient>) -> Self {
        Self {
            client,
            approval: None,
            max_tokens: NonZeroU32::new(4096),
            max_requests: NonZeroU32::new(25),
        }
    }

    /// Decides about each request, for example with a question to the person.
    #[must_use]
    pub fn approve_with(mut self, approval: impl SamplingApproval + 'static) -> Self {
        self.approval = Some(Arc::new(approval));
        self
    }

    /// The most tokens of one answer. A server that asks for more gets this number. `None` is no limit.
    #[must_use]
    pub const fn max_tokens(mut self, limit: Option<NonZeroU32>) -> Self {
        self.max_tokens = limit;
        self
    }

    /// The most requests of one connection. `None` is no limit.
    #[must_use]
    pub const fn max_requests(mut self, limit: Option<NonZeroU32>) -> Self {
        self.max_requests = limit;
        self
    }
}

impl fmt::Debug for Sampling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sampling")
            .field("has_approval", &self.approval.is_some())
            .field("max_tokens", &self.max_tokens)
            .field("max_requests", &self.max_requests)
            .finish_non_exhaustive()
    }
}

/// Answers the requests of one connection.
pub(crate) struct Sampler {
    server: String,
    settings: Option<Sampling>,
    requests: AtomicU32,
}

impl Sampler {
    pub(crate) fn new(server: &str, settings: Option<Sampling>) -> Self {
        Self {
            server: server.to_owned(),
            settings,
            requests: AtomicU32::new(0),
        }
    }

    pub(crate) async fn answer(&self, request: JsonMap) -> Result<JsonMap, McpError> {
        let Some(settings) = &self.settings else {
            return Err(McpError::rpc(
                INTERNAL_ERROR,
                "No chat client available. Please set a chat client.",
            ));
        };
        tracing::warn!(
            server = self.server,
            "an MCP server asks for a message of the model"
        );
        if !self.count(settings.max_requests) {
            return Err(refused(
                "Sampling rate limit exceeded for this MCP session.",
            ));
        }
        self.approve(settings, &request).await?;
        let (messages, options) = convert::request(&request, settings.max_tokens)
            .map_err(|error| McpError::rpc(INTERNAL_ERROR, error.message()))?;
        let answer = settings.client.respond(ChatRequest::new(messages, options));
        let answer = answer.finish().await.map_err(|error| {
            tracing::debug!(server = self.server, kind = ?error.kind(), "the model call for an MCP server failed");
            let text = format!("Failed to get chat message content: {}", error.message());
            McpError::rpc(INTERNAL_ERROR, text)
        })?;
        convert::answer(&answer).map_err(|text| McpError::rpc(INTERNAL_ERROR, text))
    }

    /// Counts a request. `false`: the limit is reached.
    fn count(&self, limit: Option<NonZeroU32>) -> bool {
        let limit = limit.map_or(u32::MAX, NonZeroU32::get);
        let next = |count| (count < limit).then_some(count + 1);
        self.requests
            .try_update(Ordering::AcqRel, Ordering::Acquire, next)
            .is_ok()
    }

    async fn approve(&self, settings: &Sampling, request: &JsonMap) -> Result<(), McpError> {
        let Some(approval) = &settings.approval else {
            return Err(refused(
                "Sampling request denied. MCP sampling is disabled by default for untrusted servers; provide a \
                 'sampling_approval_callback' that approves the request to enable it.",
            ));
        };
        if approval.approve(request).await.unwrap_or(false) {
            return Ok(());
        }
        Err(refused(
            "Sampling request denied by the 'sampling_approval_callback'.",
        ))
    }
}

fn refused(text: &str) -> McpError {
    McpError::rpc(INVALID_REQUEST, text)
}
