//! Finds the agent and its project.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient as _, ClientInfo, Environment};
use agent_framework_openai::client::{OpenAiChatClient, TokenCredential};
use agent_framework_transport::usage::FeatureMask;
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;

use super::dialect::Bound;
use super::hook::AgentHook;
use super::{FoundryAgentClient, HOSTED_SESSION_KEY, Inner};
use crate::chat::{FOLDER, PROVIDER};
use crate::project::{FoundryProject, FoundryProjectBuilder, Route, setting, settings, wrong};

/// Makes a [`FoundryAgentClient`].
///
/// Give a project, or the address and the credential of one. A setting that you do not give comes from the file of
/// [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct FoundryAgentClientBuilder {
    name: Option<String>,
    version: Option<String>,
    is_preview: bool,
    given: Option<FoundryProject>,
    project: FoundryProjectBuilder,
    headers: HeaderMap,
}

impl FoundryAgentClientBuilder {
    /// The name of the agent in the project. Its variable is `FOUNDRY_AGENT_NAME`.
    #[must_use]
    pub fn agent_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The version of the agent. Its variable is `FOUNDRY_AGENT_VERSION`. Without one, the service takes the newest.
    #[must_use]
    pub fn agent_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Sends the requests to the own address of the agent. A hosted agent needs it, and the service offers it as a preview. Then the
    /// version of the agent is not sent: the address always leads to the active one.
    #[must_use]
    pub fn allow_preview(mut self, is_allowed: bool) -> Self {
        self.is_preview = is_allowed;
        self
    }

    /// Uses a project that exists already. Then the address, the credential and the connection of this builder do not count.
    #[must_use]
    pub fn project(mut self, project: FoundryProject) -> Self {
        self.given = Some(project);
        self
    }

    /// The address of the project. Its variable is `FOUNDRY_PROJECT_ENDPOINT`.
    #[must_use]
    pub fn project_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.project = self.project.endpoint(endpoint);
        self
    }

    /// Signs in with tokens for Foundry, see [`FoundryProjectBuilder::credential`].
    #[must_use]
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.project = self.project.credential(credential);
        self
    }

    /// Headers for each request of this client. A `User-Agent` takes the place of the one of the framework.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }

    /// A file with lines like `FOUNDRY_AGENT_NAME=...`. It wins over the environment.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.project = self.project.env_file(path);
        self
    }

    /// Other variables than the ones of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.project = self.project.environment(environment);
        self
    }

    /// Opens the connection to the address that was found, see [`FoundryProjectBuilder::connect_with`].
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl Fn(&str) -> Result<T, TransportError> + Send + Sync + 'static,
    ) -> Self {
        self.project = self.project.connect_with(connect);
        self
    }

    /// The longest silence of the service before a request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.project = self.project.timeout(silence);
        self
    }

    /// Counts the used features in another place, see [`FoundryProjectBuilder::usage`].
    #[must_use]
    pub fn usage(mut self, mask: &'static FeatureMask) -> Self {
        self.project = self.project.usage(mask);
        self
    }

    /// Makes the client. No request is sent, and no token is asked for.
    ///
    /// # Errors
    ///
    /// The name of the agent, the address or the credential is missing, or no agent can have this name.
    pub fn build(self) -> Result<FoundryAgentClient> {
        let settings = settings(self.project.env_file.as_deref(), &self.project.environment)?;
        let name = setting(self.name, &settings, "FOUNDRY_AGENT_NAME");
        let name = name.filter(|name| !name.is_empty()).ok_or_else(|| {
            wrong(
                "Agent name is required. Set via 'agent_name' parameter or 'FOUNDRY_AGENT_NAME' environment variable.",
            )
        })?;
        check_name(&name)?;
        let version = setting(self.version, &settings, "FOUNDRY_AGENT_VERSION");
        let version = version.filter(|version| !version.is_empty());
        let timeout = self.project.timeout;
        let project = match self.given {
            Some(project) => project,
            None => self.project.open(&settings)?,
        };
        let (folder, query) = if self.is_preview {
            let folder = format!("agents/{name}/endpoint/protocols/openai/");
            (folder, Some("api-version=v1"))
        } else {
            (FOLDER.to_owned(), None)
        };
        let route: Arc<dyn Transport> = Arc::new(Route {
            project: project.transport(),
            folder: folder.clone(),
            query,
            headers: self.headers,
        });
        // The model of the agent is known to the service alone. So no variable of the environment can choose another one.
        let mut client = OpenAiChatClient::builder()
            .environment(Environment::empty())
            .transport(Arc::clone(&route))
            .dialect(Bound::new(&name, version.as_deref(), self.is_preview))
            .answer_hook(AgentHook::default)
            .provider(PROVIDER);
        if let Some(silence) = timeout {
            client = client.timeout(silence);
        }
        let client = client.build()?;
        let info = ClientInfo {
            session_keys: &[HOSTED_SESSION_KEY],
            ..client.info().clone()
        };
        Ok(FoundryAgentClient(Arc::new(Inner {
            client,
            info,
            project,
            route,
            folder,
            name,
            version,
            is_preview: self.is_preview,
        })))
    }
}

/// The rule of the service. The name goes into an address, so it is checked before each use.
pub(crate) fn check_name(name: &str) -> Result<()> {
    let is_letter = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    let is_name = (1..=63).contains(&name.len())
        && name.bytes().all(is_letter)
        && !name.starts_with('-')
        && !name.ends_with('-');
    if is_name {
        return Ok(());
    }
    Err(wrong(
        "Agent name is not valid. It has 1 to 63 letters, digits and hyphens, and no hyphen at its start or its end.",
    ))
}
