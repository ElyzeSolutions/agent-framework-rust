//! The models of a project.

mod builder;
mod dialect;
mod hook;
mod reasoning;

use std::fmt;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_openai::request::RequestBody;

pub use builder::FoundryChatClientBuilder;
pub(crate) use dialect::clean_include;
pub(crate) use hook::FoundryHook;

use crate::features;
use crate::project::FoundryProject;

/// The name of the provider in traces.
pub(crate) const PROVIDER: &str = "azure.ai.foundry";

/// A client for a model of a Foundry project. It speaks the Responses API.
///
/// A clone is the same client. One client serves many conversations at the same time: it keeps nothing about a call.
///
/// ```no_run
/// use agent_framework_foundry::{FoundryChatClient, project::CachedCredential};
/// # fn example(credential: CachedCredential) -> Result<(), agent_framework_core::types::Error> {
/// let client = FoundryChatClient::builder()
///     .project_endpoint("https://name.services.ai.azure.com/api/projects/project")
///     .model("gpt-5-mini")
///     .credential(credential)
///     .build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FoundryChatClient {
    inner: OpenAiChatClient,
    project: FoundryProject,
}

impl FoundryChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> FoundryChatClientBuilder {
        FoundryChatClientBuilder::default()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        self.inner.model().unwrap_or_default()
    }

    /// The project of this client. Other clients can use it too.
    #[must_use]
    pub fn project(&self) -> &FoundryProject {
        &self.project
    }

    /// The address that the client sends to. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> String {
        let endpoint = self.project.endpoint();
        endpoint.map_or_else(|| "Unknown".to_owned(), |url| format!("{url}/{FOLDER}"))
    }

    /// Writes the body of a request and sends nothing.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<RequestBody> {
        self.inner.prepare(request)
    }
}

/// The part of a project with the API of the models.
pub(crate) const FOLDER: &str = "openai/v1/";

impl ChatClient for FoundryChatClient {
    fn info(&self) -> &ClientInfo {
        self.inner.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let client = self.clone();
        let stop = request.call.stop.clone();
        // A stream that nobody reads is not a use of the feature.
        let mut stream = ChatStream::from_future(async move {
            client.project.mark(features::CHAT_CLIENT);
            Ok(client.inner.respond(request))
        });
        stream.follow(&stop);
        stream
    }
}

impl fmt::Debug for FoundryChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryChatClient")
            .field("model", &self.model())
            .field("project", &self.project)
            .finish_non_exhaustive()
    }
}
