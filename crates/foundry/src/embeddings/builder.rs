//! Finds the model and the connection of an embedding client.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_openai::client::{CredentialError, TokenCredential};
use agent_framework_openai::embeddings::OpenAiEmbeddingClient;
use agent_framework_transport::usage::FeatureMask;
use agent_framework_transport::{BoxFuture, Transport, TransportError};
use http::HeaderMap;
use http::header::{HeaderValue, USER_AGENT};

use super::dialect::Models;
use super::{FoundryEmbeddingClient, FoundryEmbeddingSettings, Inner, MODELS_SCOPE, address};
use crate::chat::PROVIDER;
use crate::project::{Connector, FoundryProject, FoundryProjectBuilder, Route, settings, wrong};

/// Makes a [`FoundryEmbeddingClient`].
///
/// Give one of these: a project, the address and the credential of a project, or a Foundry Models endpoint with a key or a credential.
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment: the model from
/// `FOUNDRY_EMBEDDING_MODEL`, the addresses from `FOUNDRY_MODELS_ENDPOINT` or `FOUNDRY_PROJECT_ENDPOINT` (the first one wins), and the
/// key from `FOUNDRY_MODELS_API_KEY`.
#[derive(Default)]
#[must_use = "`build` makes the client"]
pub struct FoundryEmbeddingClientBuilder {
    model: Option<String>,
    provider: Option<String>,
    endpoint: Option<String>,
    api_key: Option<Secret>,
    transport: Option<Arc<dyn Transport>>,
    given: Option<FoundryProject>,
    project: FoundryProjectBuilder,
    usage: Option<&'static FeatureMask>,
}

/// The connection that the settings describe.
struct Found {
    transport: Arc<dyn Transport>,
    url: Option<String>,
    usage: &'static FeatureMask,
    project_endpoint: Option<String>,
    endpoint: Option<String>,
}

fn text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl FoundryEmbeddingClientBuilder {
    /// The deployment of the model, for example `text-embedding-3-small`.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = text(&model.into());
        self
    }

    /// Uses the models of a project that exists already, with its login. The client opens a second connection for them.
    pub fn project(mut self, project: FoundryProject) -> Self {
        self.given = Some(project);
        self
    }

    /// The address of a project. It needs a [`credential`](Self::credential).
    pub fn project_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.project.endpoint = text(&endpoint.into());
        self
    }

    /// A Foundry Models endpoint, for example `https://name.services.ai.azure.com`, or a gateway before it.
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = text(&endpoint.into());
        self
    }

    /// The key for a Foundry Models endpoint.
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.api_key = Some(key.into()).filter(|key| !key.expose().trim().is_empty());
        self
    }

    /// Signs in with tokens. It goes before a key. The scope is [`FOUNDRY_SCOPE`](crate::project::FOUNDRY_SCOPE) for a project and
    /// [`MODELS_SCOPE`] for a Foundry Models endpoint. The credential is asked before each request, so give a slow one as a
    /// [`CachedCredential`](crate::project::CachedCredential).
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.project = self.project.credential(credential);
        self
    }

    /// The model, the address and the provider of an earlier client.
    pub fn settings(mut self, settings: FoundryEmbeddingSettings) -> Self {
        self.project.endpoint = settings.project_endpoint;
        self.endpoint = settings.endpoint;
        self.model(settings.model).provider(settings.provider)
    }

    /// The name of the provider in traces. The default is `azure.ai.foundry`.
    pub fn provider(mut self, name: impl Into<String>) -> Self {
        self.provider = text(&name.into());
        self
    }

    /// Headers for each request of this client.
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.project = self.project.headers(headers);
        self
    }

    /// A file with lines like `FOUNDRY_EMBEDDING_MODEL=...`. It wins over the environment.
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.project = self.project.env_file(path);
        self
    }

    /// Other variables than the ones of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.project = self.project.environment(environment);
        self
    }

    /// Sends each request through a transport of your program, for example with retries, limits and accounting. It gets the path
    /// `embeddings`.
    ///
    /// The transport knows the address, the login and its own headers. So all other settings of a connection do not count.
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.transport = Some(Arc::new(transport));
        self
    }

    /// Opens the connection to the address that was found. The client still adds the login and the headers.
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl Fn(&str) -> Result<T, TransportError> + Send + Sync + 'static,
    ) -> Self {
        self.project = self.project.connect_with(connect);
        self
    }

    /// The longest silence of the service before a request fails. The default is 10 minutes.
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.project = self.project.timeout(silence);
        self
    }

    /// Counts the used features in another place, see [`FoundryProjectBuilder::usage`].
    pub fn usage(mut self, mask: &'static FeatureMask) -> Self {
        self.project = self.project.usage(mask);
        self.usage = Some(mask);
        self
    }

    /// Makes the client. No request is sent, and no token is asked for.
    ///
    /// # Errors
    ///
    /// The model, the address or the login is missing, a project and a Foundry Models endpoint are both given, or an address has no
    /// Embeddings API.
    pub fn build(self) -> Result<FoundryEmbeddingClient> {
        let settings = settings(self.project.env_file.as_deref(), &self.project.environment)?;
        let model = self.model.clone();
        let model = model.or_else(|| {
            settings
                .text("FOUNDRY_EMBEDDING_MODEL")
                .and_then(|it| text(&it))
        });
        let model: String = settings.required("FOUNDRY_EMBEDDING_MODEL", model)?;
        let provider = self.provider.clone().unwrap_or_else(|| PROVIDER.to_owned());
        let timeout = self.project.timeout;
        let found = self.find(&settings)?;
        let mut client = OpenAiEmbeddingClient::builder()
            .environment(Environment::empty())
            .model(&model)
            .transport(found.transport)
            .dialect(Models { usage: found.usage });
        if let Some(silence) = timeout {
            client = client.timeout(silence);
        }
        Ok(FoundryEmbeddingClient(Arc::new(Inner {
            client: client.build()?,
            settings: FoundryEmbeddingSettings {
                model,
                provider,
                project_endpoint: found.project_endpoint,
                endpoint: found.endpoint,
            },
            url: found.url,
        })))
    }

    fn find(mut self, settings: &Settings) -> Result<Found> {
        if let Some(transport) = self.transport {
            return Ok(Found {
                transport,
                url: None,
                usage: self.usage.unwrap_or_else(FeatureMask::process),
                project_endpoint: None,
                endpoint: None,
            });
        }
        let wants_project = self.given.is_some() || self.project.endpoint.is_some();
        let wants_models = self.endpoint.is_some() || self.api_key.is_some();
        if wants_project && wants_models {
            return Err(wrong(
                "Foundry project embedding configuration cannot be combined with Foundry Models 'endpoint' or 'api_key' configuration.",
            ));
        }
        let known = |name: &str| settings.text(name).and_then(|it| text(&it));
        if wants_project {
            return self.in_project(settings);
        }
        if let Some(endpoint) = self
            .endpoint
            .take()
            .or_else(|| known("FOUNDRY_MODELS_ENDPOINT"))
        {
            return self.at_models(settings, endpoint);
        }
        self.project.endpoint = known("FOUNDRY_PROJECT_ENDPOINT");
        if self.project.endpoint.is_none() {
            let text = "Either 'project_endpoint', 'project', or 'endpoint' is required. Set a Foundry project endpoint via \
                        'FOUNDRY_PROJECT_ENDPOINT' or a Foundry Models endpoint via 'FOUNDRY_MODELS_ENDPOINT'.";
            return Err(Error::new(ErrorKind::SettingNotFound, text));
        }
        if self.api_key.is_some() {
            return Err(wrong(
                "A token credential is required when using a Foundry project endpoint.",
            ));
        }
        self.in_project(settings)
    }

    /// The models of a project. They have the login of the project.
    fn in_project(mut self, settings: &Settings) -> Result<Found> {
        // A project that exists already has its own headers. The ones of this client are only for its own requests.
        let headers = std::mem::take(&mut self.project.headers);
        let project = match self.given {
            Some(project) => project,
            None => self.project.open(settings)?,
        };
        let (Some(connector), Some(endpoint)) = (project.connector(), project.endpoint()) else {
            return Err(wrong(
                "The transport of a project reaches only the project, and its embedding models have another address. Give the \
                 embedding client a 'transport' or an 'endpoint'.",
            ));
        };
        let url = address::of_project(endpoint)?;
        Ok(Found {
            transport: Arc::new(Route {
                project: connector.connect(&url)?,
                folder: String::new(),
                query: None,
                headers,
            }),
            url: Some(url),
            usage: connector.usage,
            project_endpoint: Some(endpoint.to_owned()),
            endpoint: None,
        })
    }

    fn at_models(mut self, settings: &Settings, endpoint: String) -> Result<Found> {
        let url = address::of_models(&endpoint)?;
        let key = self.api_key.take();
        let key = key.or_else(|| {
            settings
                .text("FOUNDRY_MODELS_API_KEY")
                .and_then(|it| text(&it))
                .map(Secret::from)
        });
        let credential: Arc<dyn TokenCredential> = match (self.project.credential.take(), key) {
            (Some(credential), _) => credential,
            (None, Some(key)) => Arc::new(Key(key)),
            (None, None) => {
                return Err(wrong(
                    "Either 'api_key' or 'credential' must be provided for a Foundry Models endpoint.",
                ));
            }
        };
        let mut connector = self.project.connector(settings, credential, MODELS_SCOPE);
        name_both(&mut connector);
        Ok(Found {
            transport: connector.connect(&url)?,
            url: Some(url),
            usage: connector.usage,
            project_endpoint: None,
            endpoint: Some(endpoint),
        })
    }
}

/// Puts the name of the framework before the one that the program gave itself.
fn name_both(connector: &mut Connector) {
    let (Some(own), Some(product)) = (connector.headers.get(USER_AGENT), &connector.product) else {
        return;
    };
    let both = [product.as_bytes(), own.as_bytes()].join(&b' ');
    if let Ok(both) = HeaderValue::from_bytes(&both) {
        connector.headers.insert(USER_AGENT, both);
    }
}

/// A key goes to the service in the same place as a token.
struct Key(Secret);

impl TokenCredential for Key {
    fn token<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin(async { Ok(self.0.expose().to_owned()) })
    }
}

/// A header can be a key, so only the other values are shown.
impl fmt::Debug for FoundryEmbeddingClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryEmbeddingClientBuilder")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}
