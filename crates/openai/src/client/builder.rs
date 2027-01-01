//! What a program can say about a client before it exists.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::Result;
use agent_framework_core::{Environment, Secret};
use agent_framework_transport::{TokenCredential, Transport, TransportError, fixed_token};
use http::HeaderMap;

use super::api::Api;
use super::send::Sender;
use super::settings::{self, Connection};
use super::wire::{Key, key_of};

/// Opens the connection to an address.
type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// Makes a client of one API. `A` is what only this API has.
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
///
/// The client goes to Azure when you give an Azure endpoint or a credential, or when there is no key for OpenAI. A version of the API
/// alone does not choose Azure.
///
/// Another service with the same API is chosen with [`other_service`](Self::other_service). Then no variable counts.
#[derive(Default)]
pub struct ClientBuilder<A> {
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
    provider: Option<&'static str>,
    feature: Option<u8>,
    pub(super) is_other: bool,
    /// What only this API has.
    pub(crate) own: A,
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

impl<A> ClientBuilder<A> {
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
        let key: Option<Secret> = Some(key.into());
        self.key = key
            .filter(|key| !key.is_empty())
            .map(|key| fixed_token(key.expose()));
        self
    }

    /// A key that can change. The client asks for it before each request.
    #[must_use]
    pub fn api_key_provider(mut self, provider: impl TokenCredential + 'static) -> Self {
        self.key = Some(key_of(Arc::new(provider)));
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

    /// A file with lines like `OPENAI_API_KEY=...`. It wins over the environment. A program must trust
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

    /// The name of the provider in traces, for a service that is not `OpenAI`.
    #[must_use]
    pub fn provider(mut self, name: &'static str) -> Self {
        self.provider = Some(name);
        self
    }

    /// The number that says which client a process used, for a client that is built on this one. It is a number of
    /// [`features`](agent_framework_core::telemetry::features).
    #[must_use]
    pub fn feature(mut self, number: u8) -> Self {
        self.feature = Some(number);
        self
    }

    /// Goes to another service with the same API, for example `other_service("ollama", "http://localhost:11434/v1")`.
    ///
    /// Then no variable for `OpenAI` or Azure counts, so no key and no organization goes to a wrong place. Give the model and the key
    /// here. Without a key, the client sends none.
    #[must_use]
    pub fn other_service(mut self, name: &'static str, address: impl Into<String>) -> Self {
        self.is_other = true;
        self.provider(name).base_url(address)
    }

    /// Takes the part of this API out.
    pub(super) fn split(self) -> (ClientBuilder<()>, A) {
        let builder = ClientBuilder {
            model: self.model,
            key: self.key,
            credential: self.credential,
            org_id: self.org_id,
            base_url: self.base_url,
            azure_endpoint: self.azure_endpoint,
            api_version: self.api_version,
            headers: self.headers,
            env_file: self.env_file,
            environment: self.environment,
            given: self.given,
            connector: self.connector,
            timeout: self.timeout,
            provider: self.provider,
            feature: self.feature,
            is_other: self.is_other,
            own: (),
        };
        (builder, self.own)
    }

    /// Reads the settings and opens the connection. No request is sent.
    pub(crate) fn connect(mut self, api: &'static Api) -> Result<(Sender, A)> {
        let (connector, timeout) = (self.connector.take(), self.timeout.take());
        let provider = self.provider.take();
        let feature = self.feature.unwrap_or(features::OPENAI);
        let (mut found, own) = settings::resolve(self, api)?;
        found.service.provider = provider.unwrap_or(found.service.provider);
        let transport = match found.connection {
            Connection::Given(transport) => transport,
            Connection::Open { address, login } => {
                let connect = connector.unwrap_or_else(|| Box::new(open(timeout)));
                login.over(connect(&address).map_err(not_open)?)
            }
        };
        let sender = Sender {
            service: found.service,
            transport,
            query: found.query,
            by_deployment: found.by_deployment,
            idle_timeout: timeout,
            feature,
        };
        Ok((sender, own))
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
