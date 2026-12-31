//! A server asks for a message of a model.
//!
//! A server is a stranger. So the program must say yes to each request, and the answer without its function is no.

mod convert;

pub use convert::message_blocks;

use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, ChatClient, ChatRequest, share};

use crate::McpError;

/// The code of JSON-RPC for a request that the program does not accept.
const INVALID_REQUEST: i64 = -32600;
/// The code of JSON-RPC for a failure in this program.
const INTERNAL_ERROR: i64 = -32603;

/// All that the server gets when the model call failed.
const NO_CONTENT: &str = "Failed to get chat message content.";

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

/// Gets the cause of an answer that failed.
type OnFailure = Arc<dyn Fn(&Error) + Send + Sync>;

/// Lets a server ask for messages of a model.
#[derive(Clone)]
pub struct Sampling {
    client: Arc<dyn ChatClient>,
    approval: Option<Arc<dyn SamplingApproval>>,
    on_failure: Option<OnFailure>,
    max_tokens: Option<NonZeroU32>,
    max_requests: Option<NonZeroU32>,
}

impl Sampling {
    /// Uses this client. Until [`Sampling::approve_with`] sets an approval, each request is refused.
    #[must_use]
    pub fn new(client: impl ChatClient + 'static) -> Self {
        Self {
            client: share(client, |it| it),
            approval: None,
            on_failure: None,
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

    /// Gets the cause when an answer for the server fails: the error of the model client or of the approval, or why the request or the
    /// answer of the model has no form in the protocol.
    ///
    /// The server gets only a fixed text, because an error of the model client can have an address, an account or a part of a message. The
    /// log has only the kind of the error. The function runs before the server gets its answer, so it must be quick.
    #[must_use]
    pub fn on_failure(mut self, tell: impl Fn(&Error) + Send + Sync + 'static) -> Self {
        self.on_failure = Some(Arc::new(tell));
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

    /// Answers a request, and tells the program why when there is no answer.
    pub(crate) async fn answer(&self, request: JsonMap) -> Result<JsonMap, NoAnswer> {
        let result = self.ask_model(request).await;
        if let Err(NoAnswer {
            cause: Some(cause), ..
        }) = &result
        {
            tracing::warn!(
                server = self.server,
                kind = ?cause.kind(),
                "an MCP server got no message of the model"
            );
            let settings = self.settings.as_ref();
            if let Some(tell) = settings.and_then(|settings| settings.on_failure.as_ref()) {
                tell(cause);
            }
        }
        result
    }

    async fn ask_model(&self, request: JsonMap) -> Result<JsonMap, NoAnswer> {
        let Some(settings) = &self.settings else {
            return Err(NoAnswer {
                code: INTERNAL_ERROR,
                text: "No chat client available. Please set a chat client.",
                cause: None,
            });
        };
        tracing::warn!(
            server = self.server,
            "an MCP server asks for a message of the model"
        );
        if !self.count(settings.max_requests) {
            return Err(NoAnswer::refused(
                "Sampling rate limit exceeded for this MCP session.",
            ));
        }
        approve(settings, &request).await?;
        let failed = |text| move |cause| NoAnswer::failed(text, cause);
        let (messages, options) = convert::request(&request, settings.max_tokens)
            .map_err(failed("Failed to read the sampling request."))?;
        let answer = settings.client.respond(ChatRequest::new(messages, options));
        let answer = answer.finish().await.map_err(failed(NO_CONTENT))?;
        convert::answer(&answer).map_err(|text| {
            let cause = Error::new(ErrorKind::ChatClientInvalidResponse, text);
            NoAnswer::failed(text, cause)
        })
    }

    /// Counts a request. `false`: the limit is reached.
    fn count(&self, limit: Option<NonZeroU32>) -> bool {
        let limit = limit.map_or(u32::MAX, NonZeroU32::get);
        let next = |count| (count < limit).then_some(count + 1);
        self.requests
            .try_update(Ordering::AcqRel, Ordering::Acquire, next)
            .is_ok()
    }
}

async fn approve(settings: &Sampling, request: &JsonMap) -> Result<(), NoAnswer> {
    let Some(approval) = &settings.approval else {
        return Err(NoAnswer::refused(
            "Sampling request denied. MCP sampling is disabled by default for untrusted servers; provide a \
             'sampling_approval_callback' that approves the request to enable it.",
        ));
    };
    let no = NoAnswer::refused("Sampling request denied by the 'sampling_approval_callback'.");
    match approval.approve(request).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(no),
        // The answer for the server is the same as for a no.
        Err(cause) => Err(NoAnswer {
            cause: Some(cause),
            ..no
        }),
    }
}

/// Why a server gets no message. The text for the server is fixed in this program, so it can never have a part of the cause.
#[derive(Debug)]
pub(crate) struct NoAnswer {
    code: i64,
    text: &'static str,
    cause: Option<Error>,
}

impl NoAnswer {
    const fn refused(text: &'static str) -> Self {
        Self {
            code: INVALID_REQUEST,
            text,
            cause: None,
        }
    }

    const fn failed(text: &'static str, cause: Error) -> Self {
        Self {
            code: INTERNAL_ERROR,
            text,
            cause: Some(cause),
        }
    }

    /// What goes to the server.
    pub(crate) fn for_server(&self) -> McpError {
        McpError::rpc(self.code, self.text)
    }

    /// The error of a call of the program that needed the message. It has the cause, so it must not go to the server.
    pub(crate) fn for_program(&self) -> McpError {
        let cause = self.cause.as_ref().map(Error::message);
        match cause.filter(|cause| *cause != self.text) {
            None => self.for_server(),
            Some(cause) => {
                let text = self.text.trim_end_matches('.');
                McpError::rpc(self.code, format!("{text}: {cause}"))
            }
        }
    }
}
