//! The client: its settings, and one call.

mod bedrock;
mod builder;
mod call;
mod platform;
mod route;
mod wire;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Result, ShownUri};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Tool};
use agent_framework_transport::Transport;
use serde::Serialize;

pub use agent_framework_aws::{
    CredentialSource as AwsCredentials, Credentials as AwsKeys, credentials_from as aws_keys_from,
};
pub use agent_framework_core::{Environment, Secret};
pub use agent_framework_transport::{CredentialError, ExtraHeaders, TokenCredential, token_from};
pub use bedrock::Bedrock;
pub use builder::AnthropicClientBuilder;
pub use platform::{ClaudeApi, Foundry, Vertex};

use crate::request::{RequestBody, Writer};
use route::Route;

/// A client of the Anthropic Messages API, at Anthropic, Microsoft Foundry, Amazon Bedrock or Google Vertex AI.
///
/// A clone is the same client. One client serves many conversations at the same time: it keeps nothing about a call.
///
/// ```no_run
/// use agent_framework_anthropic::client::AnthropicClient;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from ANTHROPIC_CHAT_MODEL and ANTHROPIC_API_KEY.
/// let client = AnthropicClient::from_environment()?;
/// // The same models at another platform.
/// let client = AnthropicClient::bedrock().aws_region("eu-west-1").build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct AnthropicClient(Arc<Inner>);

struct Inner {
    service: Service,
    info: ClientInfo,
    transport: Arc<dyn Transport>,
    route: Route,
    betas: Vec<String>,
    idle_timeout: Option<Duration>,
    most_pauses: u32,
}

/// The settings that a client found. `Debug` shows no secret, so a program can log them.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Service {
    /// The name of the provider for traces: `anthropic`, `azure.ai.foundry`, `aws.bedrock` or `google.vertex.ai`.
    pub provider: &'static str,
    /// The model, when a request names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The address that the client sends to, with a slash at the end. A transport of the program knows it alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The version of the API.
    pub api_version: String,
    /// The names of the headers that the program gave. A value can be a secret.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub header_names: Vec<String>,
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Without `..`, so that nobody forgets a new field.
        let Self {
            provider,
            model,
            url,
            api_version,
            header_names,
        } = self;
        f.debug_struct("Service")
            .field("provider", provider)
            .field("model", model)
            .field("url", &url.as_deref().map(ShownUri))
            .field("api_version", api_version)
            .field("header_names", header_names)
            .finish()
    }
}

impl AnthropicClient {
    /// Starts to make a client of the Claude API.
    #[must_use]
    pub fn builder() -> AnthropicClientBuilder {
        AnthropicClientBuilder::default()
    }

    /// Starts to make a client of Microsoft Foundry.
    #[must_use]
    pub fn foundry() -> AnthropicClientBuilder<Foundry> {
        AnthropicClientBuilder::default()
    }

    /// Starts to make a client of Amazon Bedrock.
    #[must_use]
    pub fn bedrock() -> AnthropicClientBuilder<Bedrock> {
        AnthropicClientBuilder::default()
    }

    /// Starts to make a client of Google Vertex AI.
    #[must_use]
    pub fn vertex() -> AnthropicClientBuilder<Vertex> {
        AnthropicClientBuilder::default()
    }

    /// A client of the Claude API with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// The key is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The settings that the client found. An address with a password keeps it here, and `Debug` hides it.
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
    /// The platforms write some of its fields elsewhere: Bedrock and Vertex AI have the model in the address.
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
            betas: &self.betas,
        };
        writer.write(request)
    }
}

impl ChatClient for AnthropicClient {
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
        Some(crate::request::web_search())
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        crate::request::shell(tool).map(Some)
    }
}

impl fmt::Debug for AnthropicClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("AnthropicClient")
            .field(&self.0.service)
            .finish()
    }
}
