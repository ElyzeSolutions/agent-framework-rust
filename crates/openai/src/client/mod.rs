//! The client: its settings, and one call.

mod api;
mod builder;
mod call;
mod send;
mod settings;
mod wire;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Tool};

pub use agent_framework_core::Environment;
pub use agent_framework_transport::{CredentialError, ExtraHeaders, TokenCredential, token_from};
pub use builder::ClientBuilder;
pub use settings::Service;
pub use wire::AZURE_SCOPE;

pub(crate) use api::Api;
pub(crate) use send::{EVENTS, JSON, Sender, describe, describe_call};

use crate::request::{Dialect, OpenAi, RequestBody, ToolCache, Writer};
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
    sender: Sender,
    info: ClientInfo,
    dialect: Arc<dyn Dialect>,
    hook: Option<HookMaker>,
    tools: ToolCache,
}

/// The settings of the Responses API.
static RESPONSES: Api = Api {
    openai_models: &["OPENAI_CHAT_MODEL", "OPENAI_MODEL"],
    azure_models: &["AZURE_OPENAI_CHAT_MODEL", "AZURE_OPENAI_MODEL"],
    azure_version: "preview",
    by_deployment: false,
};

/// What a builder has only for the Responses API.
#[derive(Default)]
pub struct Responses {
    dialect: Option<Arc<dyn Dialect>>,
    hook: Option<HookMaker>,
}

/// Makes an [`OpenAiChatClient`].
pub type OpenAiChatClientBuilder = ClientBuilder<Responses>;

impl OpenAiChatClientBuilder {
    /// Changes requests for a service that speaks this API in its own way.
    #[must_use]
    pub fn dialect(mut self, dialect: impl Dialect + 'static) -> Self {
        self.own.dialect = Some(Arc::new(dialect));
        self
    }

    /// Changes how answers are read, for a service that sends more than `OpenAI`. The function makes one hook for each request, so a hook
    /// can remember what it saw in its answer.
    #[must_use]
    pub fn answer_hook<H: AnswerHook + 'static>(
        mut self,
        make: impl Fn() -> H + Send + Sync + 'static,
    ) -> Self {
        self.own.hook = Some(Box::new(move || Arc::new(make())));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiChatClient> {
        let (sender, own) = self.connect(&RESPONSES)?;
        let info = ClientInfo {
            stores_by_default: true,
            continuation_options: &["previous_response_id", "conversation", "continuation_token"],
            ..sender.info()
        };
        Ok(OpenAiChatClient(Arc::new(Inner {
            sender,
            info,
            dialect: own.dialect.unwrap_or_else(|| Arc::new(OpenAi)),
            hook: own.hook,
            tools: ToolCache::default(),
        })))
    }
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
        &self.0.sender.service
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.0.sender.service.model.as_deref()
    }

    /// The address of the service with a slash at the end. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> &str {
        self.0.sender.service.url.as_deref().unwrap_or("Unknown")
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
            model: self.sender.service.model.as_deref(),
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

    fn web_search_tool(&self) -> Option<Tool> {
        Some(crate::request::WebSearch::default().into())
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        crate::request::local_shell(tool).map(Some)
    }
}

impl fmt::Debug for OpenAiChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OpenAiChatClient")
            .field(&self.0.sender.service)
            .finish()
    }
}
