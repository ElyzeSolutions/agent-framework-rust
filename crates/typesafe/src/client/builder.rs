use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::UserAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ClientInfo, Environment, Secret, Settings};
use agent_framework_transport::{Login, Transport, TransportError, secret_header};
use http::HeaderMap;
use http::header::AUTHORIZATION;

use super::{Inner, TypeSafeChatClient};
use crate::{Questions, TYPESAFE_URL};

/// The silence that the Python client allows too.
const USUAL_TIMEOUT: Duration = Duration::from_secs(10);

/// Opens the connection to an address.
type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// Makes a [`TypeSafeChatClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct TypeSafeChatClientBuilder {
    api_key: Option<Secret>,
    model: Option<String>,
    base_url: Option<String>,
    questions: Option<Questions>,
    tool_calls: Option<NonZeroUsize>,
    env_file: Option<PathBuf>,
    environment: Environment,
    timeout: Option<Duration>,
    connector: Option<Connector>,
    given: Option<Arc<dyn Transport>>,
}

impl TypeSafeChatClientBuilder {
    /// The key. Without it `TYPESAFE_API_KEY` counts.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.api_key = Some(key.into()).filter(|key| !key.is_empty());
        self
    }

    /// The model for a request that names none. Without it `TYPESAFE_DEFAULT_MODEL` counts, and then [`USUAL_MODEL`](crate::USUAL_MODEL).
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into()).filter(|model| !model.is_empty());
        self
    }

    /// The address of the service. Without it `TYPESAFE_BASE_URL` counts, and then [`TYPESAFE_URL`].
    #[must_use]
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = Some(url.into()).filter(|url| !url.is_empty());
        self
    }

    /// The questions for a request without a response format. Use it when another part of the framework calls the client.
    #[must_use]
    pub fn default_questions(mut self, questions: Questions) -> Self {
        self.questions = Some(questions);
        self
    }

    /// How many tools the model can call one after the other before it must answer. The usual number is 1.
    ///
    /// The count begins again with each message of a person. A tool choice that asks for a tool is not limited.
    #[must_use]
    pub fn tool_calls(mut self, most: NonZeroUsize) -> Self {
        self.tool_calls = Some(most);
        self
    }

    /// A file with lines like `TYPESAFE_API_KEY=...`. It wins over the environment.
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

    /// The longest time for an answer. The usual time is ten seconds.
    #[must_use]
    pub fn timeout(mut self, time: Duration) -> Self {
        self.timeout = Some(time);
        self
    }

    /// Sends each request through a transport of your program, for example with retries, limits and accounting.
    ///
    /// The transport knows the address and the credentials. So `api_key`, `base_url` and the settings of the environment do not count, and
    /// it keeps its own times too.
    #[must_use]
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.given = Some(Arc::new(transport));
        self
    }

    /// Opens the connection to an address that the client found. The client still adds the credentials.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.connector = Some(Box::new(|url| Ok(Arc::new(connect(url)?))));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// There is no key, the address has a wrong form, or a default question is wrong.
    pub fn build(mut self) -> Result<TypeSafeChatClient> {
        if let Some(questions) = &self.questions {
            questions.check("default_questions")?;
        }
        let (transport, service_url) = if let Some(transport) = self.given.take() {
            (transport, None)
        } else {
            let (transport, url) = self.open()?;
            (transport, Some(url))
        };
        let info = ClientInfo {
            provider: "typesafe.ai".into(),
            model: self.model.clone(),
            server_address: transport.server_address().map(str::to_owned),
            has_no_streams: true,
            ..ClientInfo::default()
        };
        Ok(TypeSafeChatClient(Arc::new(Inner {
            transport,
            service_url,
            info,
            model: self.model,
            questions: self.questions,
            tool_calls: self.tool_calls.map_or(1, NonZeroUsize::get),
        })))
    }

    fn open(&mut self) -> Result<(Arc<dyn Transport>, String)> {
        let settings = Settings::new("TYPESAFE_").with_environment(self.environment.clone());
        let settings = match &self.env_file {
            Some(path) => settings.with_env_file(path)?,
            None => settings,
        };
        let key: Secret = settings.required("api_key", self.api_key.take())?;
        if self.model.is_none() {
            self.model = settings.text("default_model");
        }
        let url = self.base_url.take().or_else(|| settings.text("base_url"));
        let url = address(url.as_deref().unwrap_or(TYPESAFE_URL))?;
        let mut headers = HeaderMap::new();
        let key = secret_header(&format!("Bearer {}", key.expose().trim())).map_err(not_open)?;
        headers.insert(AUTHORIZATION, key);
        UserAgent::new(&settings).name_client(&mut headers);
        let time = self.timeout.unwrap_or(USUAL_TIMEOUT);
        let connect = self
            .connector
            .take()
            .unwrap_or_else(|| Box::new(move |url| connect(url, time)));
        let transport = connect(&url).map_err(not_open)?;
        Ok((Arc::new(Login::new(transport, headers)), url))
    }
}

#[cfg(feature = "reqwest")]
fn connect(url: &str, time: Duration) -> Result<Arc<dyn Transport>, TransportError> {
    let transport = agent_framework_transport::HttpTransport::new(url)?;
    Ok(Arc::new(transport.with_silence(time)))
}

#[cfg(not(feature = "reqwest"))]
fn connect(_: &str, _: Duration) -> Result<Arc<dyn Transport>, TransportError> {
    let kind = agent_framework_transport::TransportErrorKind::Other;
    let text = "the feature `reqwest` is off, so the client needs a transport";
    Err(TransportError::new(kind, text))
}

fn not_open(error: TransportError) -> Error {
    let text = format!("The client cannot connect: {error}");
    Error::new(ErrorKind::InvalidValue, text).with_source(error)
}

/// The address without a slash at the end. An error does not repeat it, because it can hold a password.
fn address(url: &str) -> Result<String> {
    let wrong = |what: &str| {
        let text = format!("The base_url of TypeSafe {what}.");
        Error::new(ErrorKind::InvalidValue, text)
    };
    let (_, rest) = url
        .split_once("://")
        .ok_or_else(|| wrong("must begin with https:// or http://"))?;
    if rest.split('/').next().unwrap_or_default().contains('@') {
        return Err(wrong("cannot have a name and a password"));
    }
    if rest.contains(['?', '#']) {
        return Err(wrong("cannot have a query"));
    }
    Ok(url.trim_end_matches('/').to_owned())
}
