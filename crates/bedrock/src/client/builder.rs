//! What a program can say about a client before it exists.

use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_aws::{CredentialSource, Credentials, Login};
use agent_framework_core::types::{Result, ShownUri};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;

use super::connection::{self, AwsSession, Connection};

/// Opens the connection to an address.
pub(super) type Connector =
    Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// A client that a [`Builder`] can make.
pub trait Buildable: Sized + sealed::Sealed {
    /// The name of the setting with the model, after `BEDROCK_`.
    #[doc(hidden)]
    const MODEL: &'static str;

    #[doc(hidden)]
    fn from_parts(connection: Connection, model: Option<String>) -> Result<Self>;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::BedrockChatClient {}
    impl Sealed for crate::BedrockEmbeddingClient {}
}

/// Makes a [`BedrockChatClient`](crate::BedrockChatClient) or a [`BedrockEmbeddingClient`](crate::BedrockEmbeddingClient).
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
///
/// - The region: [`region`](Self::region), the [`AwsSession`], `BEDROCK_REGION`, `AWS_REGION`, `AWS_DEFAULT_REGION`, the profile,
///   `us-east-1`.
/// - The login: the keys or the API key that you give, the [`AwsSession`], `BEDROCK_ACCESS_KEY` with `BEDROCK_SECRET_KEY` and
///   `BEDROCK_SESSION_TOKEN`, the API key in `AWS_BEARER_TOKEN_BEDROCK`, then the usual keys in `AWS_ACCESS_KEY_ID`,
///   `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN`, and last the profile.
///
/// The [profile](agent_framework_aws::Profile) is the one in `AWS_PROFILE`, or `default`. Its files are read when the client is made. The
/// client does not start a single sign-on, does not take a role and does not ask for the identity of a machine. Give a
/// [`CredentialSource`] for them.
pub struct Builder<C> {
    pub(super) model: Option<String>,
    pub(super) region: Option<String>,
    pub(super) base_url: Option<String>,
    pub(super) access_key: Option<Secret>,
    pub(super) secret_key: Option<Secret>,
    pub(super) session_token: Option<Secret>,
    pub(super) login: Option<Login>,
    pub(super) session: AwsSession,
    pub(super) headers: HeaderMap,
    pub(super) transport: Option<Arc<dyn Transport>>,
    pub(super) connector: Option<Connector>,
    pub(super) timeout: Option<Duration>,
    env_file: Option<PathBuf>,
    environment: Environment,
    client: PhantomData<fn() -> C>,
}

macro_rules! texts {
    ($($(#[$doc:meta])* $name:ident: $type:ty,)*) => {
        $($(#[$doc])*
        #[must_use]
        pub fn $name(mut self, $name: impl Into<$type>) -> Self {
            self.$name = Some($name.into()).filter(|text| !text.is_empty());
            self
        })*
    };
}

impl<C: Buildable> Builder<C> {
    pub(crate) fn new() -> Self {
        Self {
            model: None,
            region: None,
            base_url: None,
            access_key: None,
            secret_key: None,
            session_token: None,
            login: None,
            session: AwsSession::default(),
            headers: HeaderMap::new(),
            transport: None,
            connector: None,
            timeout: None,
            env_file: None,
            environment: Environment::default(),
            client: PhantomData,
        }
    }

    texts! {
        /// The id or the ARN of the model, of an inference profile, or of a prompt in Prompt Management.
        model: String,
        /// The region, for example `eu-central-1`.
        region: String,
        /// Another address than the one of the region, for example of a private endpoint.
        base_url: String,
        /// The public part of a key. It counts only together with [`secret_key`](Self::secret_key).
        access_key: Secret,
        /// The secret part of a key.
        secret_key: Secret,
        /// The token of keys that end after some time.
        session_token: Secret,
    }

    /// Where the keys come from, for example a role.
    #[must_use]
    pub fn credentials(mut self, source: impl CredentialSource + 'static) -> Self {
        self.login = Some(Login::Keys(Arc::new(source)));
        self
    }

    /// An API key of Amazon Bedrock. It goes out as a bearer token, and nothing is signed.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        let key = Some(key.into()).filter(|key| !key.is_empty());
        self.login = key.map(Login::Bearer).or(self.login);
        self
    }

    /// The identity and the region that several clients share.
    #[must_use]
    pub fn session(mut self, session: AwsSession) -> Self {
        self.session = session;
        self
    }

    /// Headers for each request. They win over the ones of the client.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }

    /// A file with lines like `BEDROCK_REGION=...`. It wins over the environment.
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
    /// The transport knows the address and the login. So the client reads no keys, signs nothing, and `headers` do not count. To sign
    /// inside of your transport, put a [`SigningTransport`](agent_framework_aws::SigningTransport) into it.
    #[must_use]
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.transport = Some(Arc::new(transport));
        self
    }

    /// Opens the connection to an address that the client found. The client still signs, and it adds its headers.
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

    /// Reads the settings and makes the client. No request is sent, and nobody looks for keys yet.
    ///
    /// # Errors
    ///
    /// A setting is missing or not valid.
    pub fn build(mut self) -> Result<C> {
        let environment = std::mem::take(&mut self.environment);
        let mut settings = Settings::new("BEDROCK_").with_environment(environment);
        if let Some(file) = self.env_file.take() {
            settings = settings.with_env_file(file)?;
        }
        let model = self.model.take().or_else(|| settings.text(C::MODEL));
        C::from_parts(connection::open(self, &settings)?, model)
    }
}

/// The keys could be in a value here, so only the names are shown.
impl<C> fmt::Debug for Builder<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder")
            .field("model", &self.model)
            .field("region", &self.region)
            .field("base_url", &self.base_url.as_deref().map(ShownUri))
            .finish_non_exhaustive()
    }
}

impl From<Credentials> for AwsSession {
    fn from(credentials: Credentials) -> Self {
        Self::new().credentials(credentials)
    }
}
