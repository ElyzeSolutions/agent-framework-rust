//! Finds the model and the project of a chat client.

use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_core::types::Result;
use agent_framework_openai::client::{OpenAiChatClient, TokenCredential};
use agent_framework_transport::usage::FeatureMask;
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;

use super::dialect::Models;
use super::hook::FoundryHook;
use super::{FOLDER, FoundryChatClient, PROVIDER};
use crate::project::{FoundryProject, FoundryProjectBuilder, Route, setting, settings, wrong};

/// Makes a [`FoundryChatClient`].
///
/// Give a project, or the address and the credential of one. A setting that you do not give comes from the file of
/// [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct FoundryChatClientBuilder {
    model: Option<String>,
    given: Option<FoundryProject>,
    project: FoundryProjectBuilder,
    headers: HeaderMap,
}

impl FoundryChatClientBuilder {
    /// The name of the deployment of a model. Its variable is `FOUNDRY_MODEL`.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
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

    /// A file with lines like `FOUNDRY_MODEL=...`. It wins over the environment.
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
    /// The model, the address or the credential is missing.
    pub fn build(self) -> Result<FoundryChatClient> {
        let settings = settings(self.project.env_file.as_deref(), &self.project.environment)?;
        let model = setting(self.model, &settings, "FOUNDRY_MODEL");
        let model = model.filter(|model| !model.is_empty()).ok_or_else(|| {
            wrong("Model is required. Set via 'model' parameter or 'FOUNDRY_MODEL' environment variable.")
        })?;
        let timeout = self.project.timeout;
        let project = match self.given {
            Some(project) => project,
            None => self.project.open(&settings)?,
        };
        let mut client = OpenAiChatClient::builder()
            .environment(Environment::empty())
            .model(model)
            .transport(Route {
                project: project.transport(),
                folder: FOLDER.to_owned(),
                query: None,
                headers: self.headers,
            })
            .dialect(Models)
            .answer_hook(FoundryHook::default)
            .provider(PROVIDER);
        if let Some(silence) = timeout {
            client = client.timeout(silence);
        }
        let inner = client.build()?;
        Ok(FoundryChatClient { inner, project })
    }
}
