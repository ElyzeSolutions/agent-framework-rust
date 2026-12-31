//! What a program can say about a client before it exists.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{ClientInfo, Environment, Secret};
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;

use super::credential::{Key, TokenCredential};
use super::settings::{self, Connection};
use super::{HookMaker, Inner, OpenAiChatClient, wire};
use crate::request::{Dialect, OpenAi, ToolCache};
use crate::response::AnswerHook;

/// Opens the connection to an address.
type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// Makes an [`OpenAiChatClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
///
/// The client goes to Azure when you give an Azure endpoint or a credential, or when there is no key for OpenAI. A version of the API
/// alone does not choose Azure.
#[derive(Default)]
pub struct OpenAiChatClientBuilder {
    pub(super) model: Option<String>,
    pub(super) key: Option<Key>,
    pub(super) credential: Option<Arc<dyn TokenCredential>>,
    pub(super) org_id: Option<String>,
    pub(super) base_url: Option<String>,
    pub(super) azure_endpoint: Option<String>,
    pub(super) api_version: Option<String>,
    pub(super) headers: HeaderMap,
    pub(super) env_file: Option<PathBuf>,
    pub(super) environment: Environment,
    pub(super) given: Option<Given>,
    connector: Option<Connector>,
    timeout: Option<Duration>,
    dialect: Option<Arc<dyn Dialect>>,
    hook: Option<HookMaker>,
    provider: Option<&'static str>,
}

/// A transport of the program.
pub(super) enum Given {
    OpenAi(Arc<dyn Transport>),
    Azure(Arc<dyn Transport>, Option<String>),
}

macro_rules! texts {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        $($(#[$doc])*
        #[must_use]
        pub fn $name(mut self, $name: impl Into<String>) -> Self {
            self.$name = Some($name.into()).filter(|text| !text.is_empty());
            self
        })*
    };
}

impl OpenAiChatClientBuilder {
    texts! {
        /// The model. At Azure it is the name of the deployment.
        model,
        /// The organization that pays at OpenAI.
        org_id,
        /// The address of the API, for example `https://api.openai.com/v1`. It is used as it is.
        base_url,
        /// The address of an Azure resource, for example `https://name.openai.azure.com`.
        azure_endpoint,
        /// The version of the API at Azure.
        api_version,
    }

    /// The key as a text.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.key = Some(key.into())
            .filter(|key| !key.is_empty())
            .map(Key::Text);
        self
    }

    /// A key that can change. The client asks for it before each request.
    #[must_use]
    pub fn api_key_provider(mut self, provider: impl TokenCredential + 'static) -> Self {
        self.key = Some(Key::Provider(Arc::new(provider)));
        self
    }

    /// Signs in at Azure with a token in place of a key.
    #[must_use]
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.credential = Some(Arc::new(credential));
        self
    }

    /// Headers for each request. They win over the ones of the client.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }

    /// A file with lines like `OPENAI_API_KEY=...`. It wins over the environment.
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
    /// The transport knows the address, the credentials and its own headers. So the client needs no key, and `headers` do not count.
    #[must_use]
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.given = Some(Given::OpenAi(Arc::new(transport)));
        self
    }

    /// The same as [`transport`](Self::transport), for a transport that goes to Azure. When it goes to one deployment, name it.
    #[must_use]
    pub fn azure_transport(
        mut self,
        transport: impl Transport + 'static,
        deployment: Option<String>,
    ) -> Self {
        let deployment = deployment.filter(|name| !name.is_empty());
        self.given = Some(Given::Azure(Arc::new(transport), deployment));
        self
    }

    /// Opens the connection to an address that the client found. The client still adds the credentials and the headers.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.connector = Some(Box::new(|address| Ok(Arc::new(connect(address)?))));
        self
    }

    /// The longest silence of the service before the request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.timeout = Some(silence);
        self
    }

    /// Changes requests for a service that speaks this API in its own way.
    #[must_use]
    pub fn dialect(mut self, dialect: impl Dialect + 'static) -> Self {
        self.dialect = Some(Arc::new(dialect));
        self
    }

    /// Changes how answers are read, for a service that sends more than `OpenAI`. The function makes one hook for each request, so a hook
    /// can remember what it saw in its answer.
    #[must_use]
    pub fn answer_hook<H: AnswerHook + 'static>(
        mut self,
        make: impl Fn() -> H + Send + Sync + 'static,
    ) -> Self {
        self.hook = Some(Box::new(move || Arc::new(make())));
        self
    }

    /// The name of the provider in traces, for a service that is not `OpenAI`.
    #[must_use]
    pub fn provider(mut self, name: &'static str) -> Self {
        self.provider = Some(name);
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(mut self) -> Result<OpenAiChatClient> {
        let (connector, dialect, timeout) = (
            self.connector.take(),
            self.dialect.take(),
            self.timeout.take(),
        );
        let (hook, provider) = (self.hook.take(), self.provider.take());
        let mut found = settings::resolve(self)?;
        found.service.provider = provider.unwrap_or(found.service.provider);
        let transport = match found.connection {
            Connection::Given(transport) => transport,
            Connection::Open { address, login } => {
                let connect = connector.unwrap_or_else(|| Box::new(open(timeout)));
                Arc::new(wire::Wire::new(connect(&address).map_err(not_open)?, login))
            }
        };
        let info = ClientInfo {
            provider: found.service.provider.into(),
            model: found.service.model.clone(),
            server_address: transport.server_address().map(str::to_owned),
            stores_by_default: true,
            continuation_options: &["previous_response_id", "conversation", "continuation_token"],
            session_keys: &[],
        };
        Ok(OpenAiChatClient(Arc::new(Inner {
            service: found.service,
            info,
            transport,
            query: found.query,
            idle_timeout: timeout,
            dialect: dialect.unwrap_or_else(|| Arc::new(OpenAi)),
            hook,
            tools: ToolCache::default(),
        })))
    }
}

#[cfg(feature = "reqwest")]
fn open(
    timeout: Option<Duration>,
) -> impl FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> {
    move |address| {
        let mut transport = agent_framework_transport::HttpTransport::new(address)?;
        if let Some(silence) = timeout {
            transport = transport.with_silence(silence);
        }
        Ok(Arc::new(transport))
    }
}

#[cfg(not(feature = "reqwest"))]
fn open(_: Option<Duration>) -> impl FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> {
    |_| {
        let kind = agent_framework_transport::TransportErrorKind::Other;
        let text = "the feature `reqwest` is off, so the client needs a transport";
        Err(TransportError::new(kind, text))
    }
}

fn not_open(error: TransportError) -> agent_framework_core::types::Error {
    let kind = agent_framework_core::types::ErrorKind::InvalidValue;
    let text = format!("The client cannot connect: {error}");
    agent_framework_core::types::Error::new(kind, text).with_source(error)
}
