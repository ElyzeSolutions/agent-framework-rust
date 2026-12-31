//! The chat client.

mod builder;
mod call;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Result, ShownUri};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Tool};

pub use builder::GeminiChatClientBuilder;
pub(crate) use call::Call;

use crate::connection::Connection;
use crate::request::{RequestBody, Writer};
use crate::signatures::Signatures;

/// A chat client of the Gemini Developer API or of Vertex AI.
///
/// A clone is the same client. One client serves many conversations at the same time.
///
/// ```no_run
/// use agent_framework_gemini::GeminiChatClient;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// // The key comes from GOOGLE_API_KEY.
/// let client = GeminiChatClient::builder().model("gemini-3-pro").build()?;
/// # Ok(())
/// # }
/// ```
///
/// Options that the framework does not know go into `extra` of the options, with the names of Python or of the REST API: for example
/// `thinking_config`, `top_k`, `safety_settings`, `cached_content` or `response_schema`.
#[derive(Clone)]
pub struct GeminiChatClient(Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) connection: Connection,
    pub(crate) info: ClientInfo,
    pub(crate) signatures: Signatures,
}

impl GeminiChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> GeminiChatClientBuilder {
        GeminiChatClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// A setting is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.0.info.model.as_deref()
    }

    /// The address of the service, without a slash at the end.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.service_url
    }

    /// Writes the body of a request and sends nothing. So a program can look at it.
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
            model: self.info.model.as_deref(),
            is_vertex: self.connection.place.is_vertex(),
            signatures: &self.signatures,
        };
        writer.write(request)
    }
}

impl ChatClient for GeminiChatClient {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let client = Arc::clone(&self.0);
        let stop = request.call.stop.clone();
        let mut stream = ChatStream::from_future(call::open(client, request));
        stream.follow(&stop);
        stream
    }

    fn web_search_tool(&self) -> Option<Tool> {
        Some(crate::tools::WebSearch::default().into())
    }
}

impl fmt::Debug for GeminiChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeminiChatClient")
            .field("model", &self.0.info.model)
            .field("service_url", &ShownUri(&self.0.connection.service_url))
            .finish_non_exhaustive()
    }
}
