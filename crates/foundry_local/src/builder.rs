//! What a program can say about a client before it exists.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::Result;
use agent_framework_core::{Environment, Settings};
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_transport::{Transport, TransportError};

use crate::dialect::FoundryLocal;
use crate::service::wrong;
use crate::setup::{Opener, Wanted, run_alone, set_up};
use crate::{Catalog, Device, Download, FoundryLocalClient, LocalService};

/// The service takes each key. It only must not be empty.
const KEY: &str = "foundry-local";

type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// Makes a [`FoundryLocalClient`].
#[derive(Default)]
pub struct FoundryLocalClientBuilder {
    model: Option<String>,
    service: Option<Arc<dyn LocalService>>,
    opener: Option<Opener>,
    catalog: Catalog,
    device: Option<Device>,
    download: Download,
    must_run_already: bool,
    prepares_later: bool,
    timeout: Option<Duration>,
    connector: Option<Connector>,
    env_file: Option<PathBuf>,
    environment: Environment,
}

impl FoundryLocalClientBuilder {
    /// The short name of a model, for example `phi-4-mini`, or the complete id of a variant. Else it comes from `FOUNDRY_LOCAL_MODEL`.
    #[must_use]
    pub fn model(mut self, name: impl Into<String>) -> Self {
        self.model = Some(name.into());
        self
    }

    /// Uses a service that the program has already.
    #[must_use]
    pub fn service(mut self, service: Arc<dyn LocalService>) -> Self {
        self.service = Some(service);
        self
    }

    /// Makes the service, for example with settings of your own. When the client cannot be made, the new service is dropped again.
    ///
    /// Without this and without [`service`](Self::service), the client uses the SDK of Microsoft, which needs the feature `sdk`.
    #[must_use]
    pub fn open_service<F>(mut self, open: impl FnOnce() -> F + Send + 'static) -> Self
    where
        F: Future<Output = Result<Arc<dyn LocalService>>> + Send + 'static,
    {
        self.opener = Some(Box::new(|| Box::pin(open())));
        self
    }

    /// The client starts nothing: the program must give a service, and its web service must run.
    #[must_use]
    pub fn without_start(mut self) -> Self {
        self.must_run_already = true;
        self
    }

    /// Loads the model with the first request, and not when the client is made. That request can take a long time.
    #[must_use]
    pub fn prepare_on_request(mut self) -> Self {
        self.prepares_later = true;
        self
    }

    /// Where to look for the model. The default is the public catalog.
    #[must_use]
    pub fn catalog(mut self, catalog: Catalog) -> Self {
        self.catalog = catalog;
        self
    }

    /// Takes the variant of the model for this processor. Else Foundry Local chooses one.
    #[must_use]
    pub fn device(mut self, device: Device) -> Self {
        self.device = Some(device);
        self
    }

    /// Gets the progress of a download from 0 to 100. It can run on another thread.
    #[must_use]
    pub fn download_progress(mut self, progress: impl Fn(f64) + Send + Sync + 'static) -> Self {
        self.download.progress = Some(Arc::new(progress));
        self
    }

    /// `true` ends a download with an error. It does not end the loading of the model or an answer.
    #[must_use]
    pub fn download_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.download.cancel = Some(cancel);
        self
    }

    /// The longest silence of the service before a request fails. The default is 10 minutes. It does not count for the preparation of the
    /// model.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.timeout = Some(silence);
        self
    }

    /// Opens the connection to the address of the service, for example with limits or accounting of your own.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.connector = Some(Box::new(|address| Ok(Arc::new(connect(address)?))));
        self
    }

    /// Reads settings from this `.env` file too. A variable of the environment does not change them.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.env_file = Some(path.into());
        self
    }

    /// The variables to read. The default is the environment of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Starts the service, finds the model and prepares it. A model that is not on this computer is downloaded.
    ///
    /// Only one client of a process does this at a time. When you drop the future, the work that runs already comes to its end.
    ///
    /// # Errors
    ///
    /// A setting is missing, the service does not start, or there is no such model. Then a service that was started here stops again.
    pub async fn build(self) -> Result<FoundryLocalClient> {
        let mut settings = Settings::new("FOUNDRY_LOCAL_").with_environment(self.environment);
        if let Some(path) = &self.env_file {
            settings = settings.with_env_file(path)?;
        }
        let wanted = Wanted {
            name: settings.required("model", self.model)?,
            catalog: self.catalog,
            device: self.device,
            download: self.download,
            starts_service: !self.must_run_already,
            prepares_now: !self.prepares_later,
        };
        let opener: Opener = match (self.service, self.opener) {
            (Some(_), Some(_)) => {
                return Err(wrong(
                    "Foundry Local is already initialized: give a service or a way to open one, and not both.",
                ));
            }
            (Some(service), None) => Box::new(|| Box::pin(std::future::ready(Ok(service)))),
            (None, _) if self.must_run_already => {
                return Err(wrong(
                    "A client that starts nothing requires an initialized service of Foundry Local.",
                ));
            }
            (None, Some(opener)) => opener,
            (None, None) => ready_opener()?,
        };
        let (connector, timeout) = (self.connector, self.timeout);
        run_alone(async move {
            let service = opener().await?;
            let shared = Arc::clone(&service);
            let is_lazy = !wanted.prepares_now;
            let download = wanted.download.clone();
            let connect = move |address: String, model| {
                let dialect = FoundryLocal {
                    model: Arc::clone(&model),
                    download,
                    is_lazy,
                };
                let mut inner = OpenAiChatCompletionClient::builder()
                    .other_service("foundry_local", address)
                    .environment(Environment::empty())
                    .api_key(KEY)
                    .model(model.id())
                    .feature(features::FOUNDRY_LOCAL)
                    .dialect(dialect);
                if let Some(timeout) = timeout {
                    inner = inner.timeout(timeout);
                }
                if let Some(connector) = connector {
                    inner = inner.connect_with(connector);
                }
                Ok(FoundryLocalClient {
                    inner: inner.build()?,
                    service: shared,
                    model,
                })
            };
            set_up(service.as_ref(), &wanted, connect).await
        })
        .await
    }
}

#[cfg(feature = "sdk")]
#[expect(clippy::unnecessary_wraps, reason = "without the feature it fails")]
fn ready_opener() -> Result<Opener> {
    Ok(Box::new(|| Box::pin(crate::sdk::usual())))
}

#[cfg(not(feature = "sdk"))]
fn ready_opener() -> Result<Opener> {
    Err(wrong(
        "The feature `sdk` of agent-framework-rust-foundry-local is off, so the client needs a service of the program.",
    ))
}

impl fmt::Debug for FoundryLocalClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryLocalClientBuilder")
            .field("model", &self.model)
            .field("catalog", &self.catalog)
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}
