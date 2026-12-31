//! An agent that lives in a Foundry project.
//!
//! The project knows its model, its instructions and its tools. A program names the agent and sends messages. It can still run
//! functions for the agent, when the definition of the agent has them.
//!
//! - [`FoundryAgent`] is the agent for a program. It keeps the handle of a hosted agent in the session.
//! - [`FoundryAgentClient`] is the client inside of it.

mod builder;
mod dialect;
mod endpoint;
mod hook;
mod hosted;
mod identity;

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::ChatAgentBuilder;
use agent_framework_core::types::{Error, ErrorKind, Result, Role};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Session};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_openai::request::RequestBody;
use agent_framework_transport::Transport;
use http::Method;
use serde_json::Value;

pub use builder::FoundryAgentClientBuilder;
pub(crate) use builder::check_name;
pub use endpoint::AgentEndpoint;
pub use hosted::FoundryAgent;
pub use identity::HostedSession;

use crate::definition::AgentDefinition;
use crate::features;
use crate::project::{FoundryProject, call};

/// The key of a session with the handle of a hosted agent. The handle names a machine of the service with files on it, so only the
/// service may give it. Never take it from a request of a user.
pub const HOSTED_SESSION_KEY: &str = "foundry_hosted_agent_session_id";

/// The key of a session with the user for whom a hosted agent works, see [`HostedSession`]. The service trusts it, so only your program may
/// set it. Never take it from a request of a user.
pub const USER_IDENTITY_KEY: &str = "foundry_hosted_agent_user_identity";

/// The field of a request and of an answer with the same handle.
const HOSTED_SESSION: &str = "agent_session_id";

/// A client for one agent of a Foundry project.
///
/// Most programs use it through a [`FoundryAgent`], see [`FoundryAgentClient::as_agent`]. A clone is the same client.
///
/// ```no_run
/// use agent_framework_core::AgentExt;
/// use agent_framework_foundry::{agent::FoundryAgentClient, project::CachedCredential};
/// # async fn example(credential: CachedCredential) -> Result<(), agent_framework_core::types::Error> {
/// let client = FoundryAgentClient::builder()
///     .project_endpoint("https://name.services.ai.azure.com/api/projects/project")
///     .agent_name("travel-guide")
///     .credential(credential)
///     .build()?;
/// let agent = client.as_agent(|agent| agent)?;
/// println!("{}", agent.run("Where is it warm in May?").await?.text());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FoundryAgentClient(Arc<Inner>);

struct Inner {
    client: OpenAiChatClient,
    info: ClientInfo,
    project: FoundryProject,
    /// The part of the project that this agent answers at.
    route: Arc<dyn Transport>,
    folder: String,
    name: String,
    version: Option<String>,
    is_preview: bool,
    /// The definition of the agent, when the program has read it already.
    definition: Option<AgentDefinition>,
}

impl FoundryAgentClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> FoundryAgentClientBuilder {
        FoundryAgentClientBuilder::default()
    }

    /// The name of the agent in the project.
    #[must_use]
    pub fn agent_name(&self) -> &str {
        &self.0.name
    }

    /// The version of the agent. Without one, the service takes the newest.
    #[must_use]
    pub fn agent_version(&self) -> Option<&str> {
        self.0.version.as_deref()
    }

    /// True when the requests go to the own address of the agent, see [`FoundryAgentClientBuilder::allow_preview`].
    #[must_use]
    pub fn is_preview(&self) -> bool {
        self.0.is_preview
    }

    /// The definition that the program gave, see [`FoundryAgentClientBuilder::published`].
    #[must_use]
    pub fn known_definition(&self) -> Option<&AgentDefinition> {
        self.0.definition.as_ref()
    }

    /// The project of this client. Other clients can use it too.
    #[must_use]
    pub fn project(&self) -> &FoundryProject {
        &self.0.project
    }

    /// The address that the client sends to. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> String {
        let endpoint = self.0.project.endpoint();
        endpoint.map_or_else(
            || "Unknown".to_owned(),
            |url| format!("{url}/{}", self.0.folder),
        )
    }

    /// Makes an agent with this client. Its name is the one of the agent in the project, and `change` can change everything.
    ///
    /// # Errors
    ///
    /// The settings do not fit together, see [`ChatAgentBuilder::build`]. Or the client knows the definition of the agent, and `change`
    /// gives some of its functions but not all.
    pub fn as_agent(
        &self,
        change: impl FnOnce(ChatAgentBuilder) -> ChatAgentBuilder,
    ) -> Result<FoundryAgent> {
        FoundryAgent::new(self.clone(), change)
    }

    /// Makes a conversation that the project keeps, and a new session that continues it.
    ///
    /// # Errors
    ///
    /// The project does not answer, or it refuses the request.
    pub async fn create_conversation(&self) -> Result<Session> {
        self.continue_in(Session::new()).await
    }

    /// The same as [`create_conversation`](Self::create_conversation), with your own id for the session.
    ///
    /// # Errors
    ///
    /// The project does not answer, or it refuses the request.
    pub async fn create_conversation_with_id(&self, id: impl Into<String>) -> Result<Session> {
        self.continue_in(Session::with_id(id)).await
    }

    async fn continue_in(&self, session: Session) -> Result<Session> {
        let body = Value::Object(serde_json::Map::new());
        let route = &*self.0.route;
        let found = call(route, Method::POST, "conversations", Some(&body), &[]).await?;
        let id = found.get("id").and_then(Value::as_str);
        let id = id.filter(|id| !id.is_empty()).ok_or_else(|| {
            let text = "The Foundry project made a conversation and gave no id.";
            Error::new(ErrorKind::IntegrationInvalidResponse, text)
        })?;
        session.set_service_id(Some(id.into()));
        Ok(session)
    }

    /// Writes the body of a request and sends nothing.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<RequestBody> {
        let mut request = request.clone();
        self.clean(&mut request);
        self.0.client.prepare(&request)
    }

    /// Takes out what an agent of the service cannot have.
    fn clean(&self, request: &mut ChatRequest) {
        // The framework puts the model of this client into a request. The service knows it already.
        let known = self.0.info.model.as_ref();
        request.options.model.take_if(|model| known == Some(model));
        // The service refuses these messages for an agent: its own instructions count.
        let entries = request.messages.entries_mut();
        let before = entries.len();
        entries.retain(|entry| {
            let role = &entry.message.role;
            *role != Role::SYSTEM && *role != Role::DEVELOPER
        });
        if entries.len() < before {
            tracing::warn!(
                agent = self.0.name,
                "Foundry agent '{}' has its own instructions; system and developer messages of the conversation are left out.",
                self.0.name
            );
        }
        if let Some(key) = request.options.extra.remove("isolation_key")
            && !key.is_null()
        {
            tracing::warn!(
                "The 'isolation_key' option is deprecated and no longer has any effect."
            );
        }
    }
}

impl ChatClient for FoundryAgentClient {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, mut request: ChatRequest) -> ChatStream {
        let client = self.clone();
        let stop = request.call.stop.clone();
        // A stream that nobody reads is not a use of the feature.
        let mut stream = ChatStream::from_future(async move {
            client.0.project.mark(features::AGENT);
            client.clean(&mut request);
            Ok(client.0.client.respond(request))
        });
        stream.follow(&stop);
        stream
    }
}

impl fmt::Debug for FoundryAgentClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryAgentClient")
            .field("agent_name", &self.0.name)
            .field("agent_version", &self.0.version)
            .field("project", &self.0.project)
            .finish_non_exhaustive()
    }
}
