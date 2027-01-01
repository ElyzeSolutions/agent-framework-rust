//! What a program can say about a client before it exists.

use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Result, ShownUri};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_transport::{TokenCredential, Transport, TransportError};
use http::HeaderMap;

use crate::CohereEmbeddingClient;
use crate::connection::{self, Connection, Wishes};

/// The service of Cohere.
#[derive(Debug)]
#[non_exhaustive]
pub struct Cohere;

/// A model of Cohere in Microsoft Foundry.
#[derive(Debug)]
#[non_exhaustive]
pub struct Foundry;

/// A service that has the models of Cohere.
pub trait Place: sealed::Sealed {
    #[doc(hidden)]
    const PROVIDER: &'static str;

    #[doc(hidden)]
    fn connect(wishes: Wishes, settings: &Settings) -> Result<Connection>;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Cohere {}
    impl Sealed for super::Foundry {}
}

impl Place for Cohere {
    const PROVIDER: &'static str = "cohere";

    fn connect(wishes: Wishes, settings: &Settings) -> Result<Connection> {
        connection::cohere(wishes, settings)
    }
}

impl Place for Foundry {
    const PROVIDER: &'static str = "azure.ai.foundry";

    fn connect(wishes: Wishes, settings: &Settings) -> Result<Connection> {
        connection::foundry(wishes, settings)
    }
}

/// Makes a [`CohereEmbeddingClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment. The model is in
/// `COHERE_EMBEDDING_MODEL`.
///
/// - [`Cohere`]: `COHERE_API_KEY` and `COHERE_BASE_URL`.
/// - [`Foundry`]: `COHERE_FOUNDRY_API_KEY`, and `COHERE_FOUNDRY_BASE_URL` or `COHERE_FOUNDRY_RESOURCE`. The address wins over the
///   resource.
pub struct Builder<P> {
    model: Option<String>,
    wishes: Wishes,
    env_file: Option<PathBuf>,
    environment: Environment,
    place: PhantomData<fn() -> P>,
}

fn text(text: impl Into<String>) -> Option<String> {
    Some(text.into()).filter(|text| !text.is_empty())
}

impl<P: Place> Builder<P> {
    pub(crate) fn new() -> Self {
        Self {
            model: None,
            wishes: Wishes::default(),
            env_file: None,
            environment: Environment::default(),
            place: PhantomData,
        }
    }

    /// The model, for example `embed-v4.0`. In Foundry it is the name of the deployment.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = text(model);
        self
    }

    /// The key as a text.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.wishes.api_key = Some(key.into()).filter(|key| !key.is_empty());
        self
    }

    /// Another address. In Foundry it ends with `/providers/cohere`.
    #[must_use]
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.wishes.base_url = text(url);
        self
    }

    /// Headers for each request. They win over the ones of the client.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.wishes.headers.extend(headers);
        self
    }

    /// A file with lines like `COHERE_API_KEY=...`. It wins over the environment. A program must trust
    /// this file, because it can name the address that gets the key.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Sends each request through a transport of your program, for example with retries, limits and accounting.
    ///
    /// The transport knows the address, the login and its own headers. So the client needs no key, and `headers` do not count.
    #[must_use]
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.wishes.transport = Some(Arc::new(transport));
        self
    }

    /// Opens the connection to an address that the client found. The client still adds the login and the headers.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.wishes.connector = Some(Box::new(|address| Ok(Arc::new(connect(address)?))));
        self
    }

    /// The longest silence of the service before the request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.wishes.timeout = Some(silence);
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing or not valid.
    pub fn build(self) -> Result<CohereEmbeddingClient> {
        let mut settings = Settings::new("COHERE_").with_environment(self.environment);
        if let Some(file) = self.env_file {
            settings = settings.with_env_file(file)?;
        }
        let model = self.model.or_else(|| settings.text("embedding_model"));
        let model = settings.required("embedding_model", model)?;
        let connection = P::connect(self.wishes, &settings)?;
        Ok(CohereEmbeddingClient::from_parts(
            P::PROVIDER,
            model,
            connection,
        ))
    }
}

impl Builder<Foundry> {
    /// The name of the resource. The address becomes `https://{resource}.services.ai.azure.com/providers/cohere`.
    #[must_use]
    pub fn resource(mut self, resource: impl Into<String>) -> Self {
        self.wishes.resource = text(resource);
        self
    }

    /// Signs in with a token of Microsoft Entra in place of a key. It wins over a key.
    #[must_use]
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.wishes.credential = Some(Arc::new(credential));
        self
    }
}

/// A header can be a key, so only the other values are shown.
impl<P> fmt::Debug for Builder<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder")
            .field("model", &self.model)
            .field("base_url", &self.wishes.base_url.as_deref().map(ShownUri))
            .field("resource", &self.wishes.resource)
            .finish_non_exhaustive()
    }
}
