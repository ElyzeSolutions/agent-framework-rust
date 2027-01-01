//! The border to a protocol implementation.
//!
//! The rest of the crate speaks only to these traits, with the JSON of the protocol. So the implementation can change, and a test
//! can use a server in memory.

mod request;

use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use http::HeaderMap;

pub use request::{Answers, McpRequest, NamedRequest};

use crate::{CallProgress, McpError, Refusal, elicitation};

/// Makes connections to one server.
pub trait McpConnector: Send + Sync {
    /// Where the server is.
    fn target(&self) -> &Target;

    /// Opens a connection and asks the server what it can do.
    fn connect(&self, setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>>;
}

/// One open connection.
pub trait McpLink: Send + Sync {
    /// What the server said about itself.
    fn facts(&self) -> &LinkFacts;

    /// Sends one request and waits for its result, as JSON of the protocol. A dropped future cancels the request.
    fn request(&self, request: McpRequest) -> BoxFuture<'_, Result<JsonMap, McpError>>;

    /// The same for a call of a tool, and `progress` hears how far the server is. A link without this method tells nothing.
    ///
    /// Only notices for this request may go to `progress`, and none after its end.
    fn request_with_progress(
        &self,
        request: McpRequest,
        _progress: CallProgress,
    ) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        self.request(request)
    }

    /// Opens the stream for changes of the lists. Only servers with protocol 2026-07-28 have it; older ones send the notices to the
    /// host without a request.
    fn watch(&self) -> BoxFuture<'_, Result<Box<dyn ListWatch>, McpError>> {
        Box::pin(std::future::ready(Err(McpError::rpc(
            crate::error::METHOD_NOT_FOUND,
            "The connection has no stream for changes.",
        ))))
    }

    /// True when the connection ended.
    fn is_closed(&self) -> bool;

    /// Ends the connection. Open requests fail.
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// A stream of changes of the lists.
pub trait ListWatch: Send {
    /// Waits for the next change. `None`: the stream ended.
    fn next(&mut self) -> BoxFuture<'_, Option<Notice>>;

    /// Ends the stream.
    fn close(&mut self) -> BoxFuture<'_, ()>;
}

/// What a server tells without a question.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Notice {
    /// The list of tools changed.
    ToolsChanged,
    /// The list of prompts changed.
    PromptsChanged,
    /// A line of the log of the server.
    Log {
        /// The level of the protocol, for example `warning`.
        level: String,
        /// The text or the JSON of the server.
        data: serde_json::Value,
    },
}

/// This program, for a server that asks or tells something.
pub trait McpHost: Send + Sync {
    /// Answers a request for a message of a model. Both sides are JSON of the protocol. The error is for the server.
    fn sample(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>>;

    /// The same when the server asks in place of the result of a call. Then the call of the program ends with the error, and the server
    /// does not get it. So the error can have the cause.
    fn sample_for_call(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        self.sample(request)
    }

    /// Brings a question of the server to the person. Both sides are JSON of the protocol. The error is for the server.
    ///
    /// A host without this method declines.
    fn elicit(&self, _request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(std::future::ready(Ok(elicitation::result("decline"))))
    }

    /// The server refused the headers [`Refusal::sent`] of the person. `true`: [`LinkSetup::headers`] has other ones now, and the request
    /// may go out one more time.
    fn renew_headers<'a>(&'a self, _refusal: &'a Refusal) -> BoxFuture<'a, bool> {
        Box::pin(std::future::ready(false))
    }

    /// Takes a notice. It must not wait.
    fn notice(&self, notice: Notice);
}

/// Where a server is, for messages and traces.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Target {
    /// An HTTP server.
    Http {
        /// Scheme, host and port. Never a path or a query: they can hold a secret.
        origin: String,
        /// The host.
        host: String,
        /// The port.
        port: u16,
    },
    /// A child process.
    Process {
        /// The program. Never the arguments: one of them can be a secret.
        command: String,
    },
    /// Something else, for example a server in memory.
    Other,
}

/// What a new connection needs.
#[derive(Clone)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an offer of its own that the server hears or not"
)]
pub struct LinkSetup {
    /// Answers requests of the server and takes its notices.
    pub host: Arc<dyn McpHost>,
    /// The headers of the person. The connection reads them before each HTTP request, so a new token works at once.
    pub headers: SharedHeaders,
    /// The program answers requests for messages of a model.
    pub offers_sampling: bool,
    /// The program shows a person the form of a server.
    pub offers_forms: bool,
    /// The program shows a person the address of a server.
    pub offers_addresses: bool,
    /// The program can follow long calls that the server runs as a task.
    pub offers_tasks: bool,
    /// The most bytes of one answer.
    pub max_response_bytes: usize,
    /// Which lines of its log the server sends, for example `warning`. A server with protocol 2026-07-28 wants it in each request.
    pub log_level: Option<String>,
    /// The version of the protocol that the program names, for example `2025-11-25`. `None`: the newest one that both sides know.
    pub protocol_version: Option<String>,
}

impl LinkSetup {
    /// A setup with this host, without headers, and with an answer limit of 16 MiB.
    #[must_use]
    pub fn new(host: Arc<dyn McpHost>) -> Self {
        Self {
            host,
            headers: SharedHeaders::default(),
            offers_sampling: false,
            offers_forms: false,
            offers_addresses: false,
            offers_tasks: false,
            max_response_bytes: 16 * 1024 * 1024,
            log_level: None,
            protocol_version: None,
        }
    }
}

/// Headers that can change while a connection is open. `Debug` shows only their names.
#[derive(Clone, Default)]
pub struct SharedHeaders(Arc<RwLock<HeaderMap>>);

impl SharedHeaders {
    /// Headers for a connection. All values are marked as secret.
    #[must_use]
    pub fn new(headers: HeaderMap) -> Self {
        let shared = Self::default();
        shared.set(headers);
        shared
    }

    /// The headers of now.
    #[must_use]
    pub fn get(&self) -> HeaderMap {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Takes new headers in place of all old ones.
    pub fn set(&self, mut headers: HeaderMap) {
        for value in headers.values_mut() {
            value.set_sensitive(true);
        }
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = headers;
    }
}

impl fmt::Debug for SharedHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers = self.get();
        f.debug_list().entries(headers.keys()).finish()
    }
}

/// What a server said about itself when the connection opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a fact of its own that the server says or not"
)]
pub struct LinkFacts {
    /// The version of the protocol.
    pub protocol_version: Option<String>,
    /// The server uses the protocol before 2026-07-28: it knows `ping` and a log level, and sends notices without a request.
    pub is_legacy: bool,
    /// It has tools.
    pub tools: bool,
    /// It has prompts.
    pub prompts: bool,
    /// It has resources.
    pub resources: bool,
    /// It has a log.
    pub logging: bool,
    /// It tells when a list changes.
    pub list_changes: bool,
    /// It can run a call as a task.
    pub tasks: bool,
    /// It has a list of skills.
    pub skills: bool,
    /// The name of the server program.
    pub server_name: Option<String>,
    /// How the server wants to be used. It is a text of the server: do not trust it.
    pub instructions: Option<String>,
}

/// Gives a request its time limit. A request that is too late is dropped, and the server gets a notice of it.
pub(crate) async fn in_time<T>(
    limit: Option<Duration>,
    work: impl Future<Output = Result<T, McpError>>,
) -> Result<T, McpError> {
    match limit {
        None => work.await,
        Some(limit) => tokio::time::timeout(limit, work)
            .await
            .unwrap_or(Err(McpError::TimedOut(limit))),
    }
}
