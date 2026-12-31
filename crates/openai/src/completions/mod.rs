//! The client of the Chat Completions API, at `OpenAI`, at Azure, or at another service with the same API.
//!
//! Another service often differs a little: it wants another field, or it sends one more. [`CompletionDialect`] has a place for each
//! difference, so a client for that service needs no copy of this code.

mod answer;
mod body;
mod choice;
mod chunks;
mod dialect;
mod messages;
mod options;
mod parts;
mod tools;
mod turns;
mod unknown;
mod usage;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery, Tool};
use serde_json::Value;
use tracing::Span;

pub use body::CompletionBody;
pub use dialect::{CompletionDialect, ReasoningField};

use crate::client::{Api, ClientBuilder, Sender, Service, describe};
use crate::request::OpenAi;
use crate::response::stream;
use body::Writer;
use chunks::Chunks;
use tools::Functions;

/// The settings of the Chat Completions API.
static COMPLETIONS: Api = Api {
    openai_models: &["OPENAI_CHAT_COMPLETION_MODEL", "OPENAI_MODEL"],
    azure_models: &["AZURE_OPENAI_CHAT_COMPLETION_MODEL", "AZURE_OPENAI_MODEL"],
    azure_version: "2024-12-01-preview",
    by_deployment: true,
};

/// A client of the Chat Completions API.
///
/// A clone is the same client. One client serves many conversations at the same time: it keeps nothing about a call. The service keeps
/// nothing either, so each request has the whole conversation.
///
/// ```no_run
/// use agent_framework_openai::completions::OpenAiChatCompletionClient;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from OPENAI_CHAT_COMPLETION_MODEL or OPENAI_MODEL, and OPENAI_API_KEY.
/// let client = OpenAiChatCompletionClient::from_environment()?;
///
/// // Another service with the same API. No variable of OpenAI counts.
/// let local = OpenAiChatCompletionClient::builder()
///     .other_service("ollama", "http://localhost:11434/v1")
///     .model("qwen3")
///     .build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OpenAiChatCompletionClient(Arc<Inner>);

struct Inner {
    sender: Sender,
    info: ClientInfo,
    dialect: Arc<dyn CompletionDialect>,
    functions: Functions,
}

/// What a builder has only for the Chat Completions API.
#[derive(Default)]
pub struct Completions {
    dialect: Option<Arc<dyn CompletionDialect>>,
}

/// Makes an [`OpenAiChatCompletionClient`].
pub type OpenAiChatCompletionClientBuilder = ClientBuilder<Completions>;

impl OpenAiChatCompletionClientBuilder {
    /// Changes requests, answers and errors for a service that speaks this API in its own way.
    #[must_use]
    pub fn dialect(mut self, dialect: impl CompletionDialect + 'static) -> Self {
        self.own.dialect = Some(Arc::new(dialect));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiChatCompletionClient> {
        let (sender, own) = self.connect(&COMPLETIONS)?;
        Ok(OpenAiChatCompletionClient(Arc::new(Inner {
            info: sender.info(),
            sender,
            dialect: own.dialect.unwrap_or_else(|| Arc::new(OpenAi)),
            functions: Functions::default(),
        })))
    }
}

impl OpenAiChatCompletionClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> OpenAiChatCompletionClientBuilder {
        OpenAiChatCompletionClientBuilder::default()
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
        self.service().model.as_deref()
    }

    /// The address of the service with a slash at the end. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> &str {
        self.service().url.as_deref().unwrap_or("Unknown")
    }

    /// Writes the body of a request and sends nothing. So a program can count its tokens or look at it.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<CompletionBody> {
        self.0.prepare(request)
    }
}

impl Inner {
    /// Only Azure refuses the search on the web. A program that names another provider knows what its service can do.
    fn has_web_search(&self) -> bool {
        self.sender.service.provider != "azure.ai.openai"
    }

    fn prepare(&self, request: &ChatRequest) -> Result<CompletionBody> {
        let writer = Writer {
            model: self.sender.service.model.as_deref(),
            functions: &self.functions,
            dialect: self.dialect.as_ref(),
            has_web_search: self.has_web_search(),
            has_tool_list: self.sender.service.is_openai(),
        };
        writer.write(request)
    }

    /// Sends the request and waits for the head of the answer.
    async fn open(&self, request: ChatRequest) -> Result<ChatStream> {
        let streamed = request.delivery == Delivery::Streamed;
        let body = self.prepare(&request)?;
        let model = body.fields.get("model").and_then(Value::as_str);
        let model = model.map(str::to_owned);
        let (bytes, extra) = (body.to_bytes()?, &request.options.extra);
        let sender = &self.sender;
        let mut out = sender.post("chat/completions", model.as_deref(), bytes, extra)?;
        describe(&mut out, &request);
        // The messages can be large, and the answer can take minutes.
        drop((request, body));
        self.dialect.before_request(model.as_deref()).await?;
        // Only the span of a request to a model has this field. Any other span ignores it.
        Span::current().record(names::OPENAI_API_TYPE, "chat_completions");
        let explain = |error| self.dialect.explain(error);
        let answer = sender.send(out).await.map_err(explain)?;
        if streamed {
            let chunks = Chunks::new(Arc::clone(&self.dialect), answer.headers, model);
            return Ok(stream::read(answer.body, chunks));
        }
        let headers = answer.headers.clone();
        let body = sender.body(answer).await.map_err(explain)?;
        let answer = answer::read(body, headers, model, self.dialect.as_ref());
        answer.map(ChatStream::from_response).map_err(explain)
    }
}

impl ChatClient for OpenAiChatCompletionClient {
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
        self.0.has_web_search().then(|| web_search(JsonMap::new()))
    }
}

impl fmt::Debug for OpenAiChatCompletionClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OpenAiChatCompletionClient")
            .field(self.service())
            .finish()
    }
}

/// The search on the web. `options` are the ones of the service, for example `user_location` or `search_context_size`; they can be empty.
///
/// Azure does not have it in this API.
#[must_use]
pub fn web_search(options: JsonMap) -> Tool {
    let mut tool = options;
    tool.insert("type".to_owned(), tools::WEB_SEARCH.into());
    Tool::service(tool)
}
