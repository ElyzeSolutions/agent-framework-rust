//! The client: its settings, and one call.

mod builder;
mod call;
mod credential;
mod environment;
mod settings;
mod wire;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};
use agent_framework_transport::Transport;

pub use builder::OpenAiChatClientBuilder;
pub use call::ExtraHeaders;
pub use credential::{AZURE_SCOPE, CredentialError, TokenCredential, token_from};
pub use environment::{Environment, Sources};
pub use settings::Service;

use crate::request::{Dialect, RequestBody, ToolCache, Writer};
use crate::response::AnswerHook;

/// A client of the OpenAI Responses API, at OpenAI, at Azure, or at a service with the same API.
///
/// A clone is the same client. One client serves many conversations at the same time: it keeps nothing about a call.
///
/// ```no_run
/// use agent_framework_openai::client::OpenAiChatClient;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from OPENAI_CHAT_MODEL or OPENAI_MODEL, and OPENAI_API_KEY.
/// let client = OpenAiChatClient::from_environment()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OpenAiChatClient(Arc<Inner>);

/// Makes the hook for one answer.
type HookMaker = Box<dyn Fn() -> Arc<dyn AnswerHook> + Send + Sync>;

struct Inner {
    service: Service,
    info: ClientInfo,
    transport: Arc<dyn Transport>,
    /// Goes after each path, for example `api-version=preview`.
    query: Option<String>,
    idle_timeout: Option<Duration>,
    dialect: Arc<dyn Dialect>,
    hook: Option<HookMaker>,
    tools: ToolCache,
}

impl OpenAiChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> OpenAiChatClientBuilder {
        OpenAiChatClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// A setting is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The settings that the client found. There is no secret in them.
    #[must_use]
    pub fn service(&self) -> &Service {
        &self.0.service
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.0.service.model.as_deref()
    }

    /// The address of the service with a slash at the end. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> &str {
        self.0.service.url.as_deref().unwrap_or("Unknown")
    }

    /// Writes the body of a request and sends nothing. So a program can count its tokens or look at it.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<RequestBody> {
        self.0.prepare(request)
    }
}

impl Inner {
    fn prepare(&self, request: &ChatRequest) -> Result<RequestBody> {
        let writer = Writer {
            model: self.service.model.as_deref(),
            tools: &self.tools,
            dialect: self.dialect.as_ref(),
        };
        writer.write(request)
    }
}

impl ChatClient for OpenAiChatClient {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let client = Arc::clone(&self.0);
        let stop = request.call.stop.clone();
        let mut stream = ChatStream::from_future(async move { client.open(request).await });
        stream.follow(&stop);
        stream
    }
}

impl fmt::Debug for OpenAiChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OpenAiChatClient")
            .field(&self.0.service)
            .finish()
    }
}
