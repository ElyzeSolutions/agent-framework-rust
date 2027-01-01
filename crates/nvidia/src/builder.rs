//! What a program can say about a client before it exists.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_openai::embeddings::{OpenAiEmbeddingClient, OpenAiEmbeddingClientBuilder};
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::dialect::Nvidia;
use crate::{NVIDIA_URL, NvidiaEmbeddingClient};

/// What a program can save about a client, to make the same one later. The key is not in it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NvidiaSettings {
    /// The model for a request that names none.
    pub model: String,
    /// The address of the service.
    pub base_url: String,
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
/// `NVIDIA_EMBEDDING_MODEL`, the key from `NVIDIA_API_KEY` and the address from `NVIDIA_BASE_URL`. No variable for `OpenAI` counts.
#[derive(Default)]
pub struct Builder {
    model: Option<String>,
    api_key: Option<Secret>,
    base_url: Option<String>,
    transport: Option<Arc<dyn Transport>>,
    env_file: Option<PathBuf>,
    environment: Environment,
    /// What goes to the client of `OpenAI` as it is.
    inner: OpenAiEmbeddingClientBuilder,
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
        self.api_key = Some(key.into()).filter(|key| !key.is_empty());
        self
    }

    /// Another address, for example of a NIM container of your own.
    #[must_use]
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = text(url);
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
        self.inner = self.inner.headers(headers);
        self
    }

    /// A file with lines like `NVIDIA_API_KEY=...`. It wins over the environment. A program must trust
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
        self.transport = Some(Arc::new(transport));
        self
    }

    /// Opens the connection to an address that the client found. The client still adds the login and the headers.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.inner = self.inner.connect_with(connect);
        self
    }

    /// The longest silence of the service before the request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.inner = self.inner.timeout(silence);
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing or not valid.
    pub fn build(self) -> Result<NvidiaEmbeddingClient> {
        let mut inner = self.inner.environment(self.environment.clone());
        let mut settings = Settings::new("NVIDIA_").with_environment(self.environment);
        if let Some(file) = self.env_file {
            inner = inner.env_file(&file);
            settings = settings.with_env_file(file)?;
        }
        let model = self.model.or_else(|| settings.text("embedding_model"));
        let model: String = settings.required("embedding_model", model)?;
        let found = if let Some(transport) = self.transport {
            // A transport knows only its host. So the address of the program counts first.
            let host = transport.server_address();
            let host = host.map(|host| format!("https://{host}"));
            inner = inner.transport(transport);
            self.base_url.or(host)
        } else {
            let key = self.api_key;
            let key = key.or_else(|| settings.text("api_key").map(Secret::from));
            inner = inner.api_key(key.ok_or_else(no_key)?);
            self.base_url.or_else(|| settings.text("base_url"))
        };
        let base_url = found.unwrap_or_else(|| NVIDIA_URL.to_owned());
        let inner = inner.other_service("nvidia", &base_url).model(&model);
        let inner = inner.feature(features::NVIDIA);
        let client: OpenAiEmbeddingClient = inner.dialect(Nvidia).build()?;
        let settings = NvidiaSettings { model, base_url };
        Ok(NvidiaEmbeddingClient::from_parts(client, settings))
    }
}

fn no_key() -> Error {
    let text =
        "An NVIDIA API key is required. Set NVIDIA_API_KEY, or give an api_key or a transport.";
    Error::new(ErrorKind::SettingNotFound, text)
}

/// A header can be a key, so only the other values are shown.
impl fmt::Debug for Builder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder")
            .field("model", &self.model)
            .field("base_url", &self.base_url.as_deref().map(ShownUri))
            .finish_non_exhaustive()
    }
}
