//! The client: its settings, and one call.

mod builder;
mod call;
mod connection;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};

pub use agent_framework_core::Environment;
pub use builder::{Buildable, Builder};
pub(crate) use connection::Connection;
pub use connection::Session;

use crate::request::{self, RequestBody};

/// A client of the Converse API of Amazon Bedrock.
///
/// A clone is the same client. One client serves many conversations at the same time: it keeps nothing about a call.
///
/// Fields of the Converse API that the framework has no option for go into [`ChatOptions::extra`], for example `guardrailConfig` or
/// `additionalModelRequestFields`. A field there wins over the one that the client writes.
///
/// ```no_run
/// use agent_framework_bedrock::BedrockChatClient;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// // The keys come from AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY.
/// let client = BedrockChatClient::builder().model("eu.anthropic.claude-sonnet-4-5").region("eu-central-1").build()?;
/// # Ok(())
/// # }
/// ```
///
/// [`ChatOptions::extra`]: agent_framework_core::ChatOptions::extra
#[derive(Clone)]
pub struct BedrockChatClient(Arc<Inner>);

struct Inner {
    model: Option<String>,
    connection: Connection,
    info: ClientInfo,
}

impl BedrockChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> Builder<Self> {
        Builder::new()
    }

    /// A client with all its settings from the environment of the process. The model is in `BEDROCK_CHAT_MODEL`.
    ///
    /// # Errors
    ///
    /// A setting is not valid.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The model for a request that names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.0.model.as_deref()
    }

    /// The region that the requests go to.
    #[must_use]
    pub fn region(&self) -> &str {
        &self.0.connection.region
    }

    /// The address of the service.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.url
    }

    /// Writes the body of a request and sends nothing. So a program can look at it.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<RequestBody> {
        request::write(request, self.model())
    }
}

impl ChatClient for BedrockChatClient {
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

impl Buildable for BedrockChatClient {
    const MODEL: &'static str = "chat_model";

    fn from_parts(connection: Connection, model: Option<String>) -> Result<Self> {
        let info = ClientInfo {
            provider: crate::PROVIDER.into(),
            model: model.clone(),
            server_address: connection.transport.server_address().map(str::to_owned),
            stores_by_default: false,
            continuation_options: &[],
        };
        Ok(Self(Arc::new(Inner {
            model,
            connection,
            info,
        })))
    }
}

impl fmt::Debug for BedrockChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BedrockChatClient")
            .field("model", &self.0.model)
            .field("connection", &self.0.connection)
            .finish()
    }
}
