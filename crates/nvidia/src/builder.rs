//! What a program can say about a client before it exists.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Result, ShownUri};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::NvidiaEmbeddingClient;
use crate::connection::{self, Wishes};

/// What a program can save about a client, to make the same one later. The key is not in it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NvidiaSettings {
    /// The model for a request that names none.
    pub model: String,
    /// The address of the service.
    pub base_url: String,
}

impl NvidiaSettings {
    pub(crate) fn new(model: String, base_url: String) -> Self {
        Self { model, base_url }
    }
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for NvidiaSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NvidiaSettings")
            .field("model", &self.model)
            .field("base_url", &ShownUri(&self.base_url))
            .finish()
    }
}

/// Makes an [`NvidiaEmbeddingClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment: the model from
/// `NVIDIA_EMBEDDING_MODEL`, the key from `NVIDIA_API_KEY` and the address from `NVIDIA_BASE_URL`.
#[derive(Default)]
pub struct Builder {
    model: Option<String>,
    wishes: Wishes,
    env_file: Option<PathBuf>,
    environment: Environment,
}

fn text(text: impl Into<String>) -> Option<String> {
    Some(text.into()).filter(|text| !text.is_empty())
}

impl Builder {
    /// The model, for example `nvidia/nemotron-3-embed-1b`.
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

    /// Another address, for example of a NIM container of your own.
    #[must_use]
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.wishes.base_url = text(url);
        self
    }

    /// The model and the address of an earlier client.
    #[must_use]
    pub fn settings(self, settings: NvidiaSettings) -> Self {
        self.model(settings.model).base_url(settings.base_url)
    }

    /// Headers for each request. They win over the ones of the client.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.wishes.headers.extend(headers);
        self
    }

    /// A file with lines like `NVIDIA_API_KEY=...`. It wins over the environment.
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
    pub fn build(self) -> Result<NvidiaEmbeddingClient> {
        let mut settings = Settings::new("NVIDIA_").with_environment(self.environment);
        if let Some(file) = self.env_file {
            settings = settings.with_env_file(file)?;
        }
        let model = self.model.or_else(|| settings.text("embedding_model"));
        let model = settings.required("embedding_model", model)?;
        let connection = connection::open(self.wishes, &settings)?;
        Ok(NvidiaEmbeddingClient::from_parts(model, connection))
    }
}

/// A header can be a key, so only the other values are shown.
impl fmt::Debug for Builder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder")
            .field("model", &self.model)
            .field("base_url", &self.wishes.base_url.as_deref().map(ShownUri))
            .finish_non_exhaustive()
    }
}
