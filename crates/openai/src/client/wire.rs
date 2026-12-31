//! The credentials and the headers of the client.

use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::telemetry::UserAgent;
use agent_framework_transport::{
    BearerToken, BoxFuture, Login as SharedLogin, ScopedToken, SocketAnswer, TokenCredential,
    Transport, TransportError, TransportRequest, TransportResponse,
};
use http::HeaderMap;
use http::header::HeaderName;

/// The scope of a token for Azure OpenAI.
pub const AZURE_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// A key: a text, or a function that gives it for each request.
pub(super) type Key = Arc<dyn BearerToken>;

/// Asks a credential before each request.
pub(super) fn key_of(credential: Arc<dyn TokenCredential>) -> Key {
    Arc::new(ScopedToken::new(credential, AZURE_SCOPE))
}

/// Only these hosts, and the hosts below them, see which features a process used.
const HOSTS: [&str; 3] = [
    "cognitiveservices.azure.com",
    "openai.azure.com",
    "services.ai.azure.com",
];

/// Which header has the key.
#[derive(Debug, Clone, Copy)]
pub(super) enum Scheme {
    /// `Authorization: Bearer ...`
    Bearer,
    /// `api-key: ...`, for a key of Azure.
    ApiKey,
}

/// What the client adds to a request.
pub(super) struct Login {
    headers: HeaderMap,
    /// `None` for a service without a key.
    key: Option<Key>,
    scheme: Scheme,
    agent: UserAgent,
}

impl Login {
    /// `address` is the place that the requests go to.
    pub(super) fn new(
        mut headers: HeaderMap,
        key: Option<Key>,
        scheme: Scheme,
        address: &str,
        settings: &Settings,
    ) -> Self {
        let agent = UserAgent::new(settings).for_service(address, &HOSTS);
        agent.name_client(&mut headers);
        Self {
            headers,
            key,
            scheme,
            agent,
        }
    }

    /// A connection with this login. A value of the program for the same header wins.
    pub(super) fn over(self, inner: Arc<dyn Transport>) -> Arc<dyn Transport> {
        let agent = self.agent;
        let login = SharedLogin::new(Arc::new(Stamped { inner, agent }), self.headers);
        Arc::new(match (self.key, self.scheme) {
            (None, _) => login,
            (Some(key), Scheme::Bearer) => login.with_token(key),
            (Some(key), Scheme::ApiKey) => {
                login.with_key([HeaderName::from_static("api-key")], key)
            }
        })
    }
}

/// Says in each request which features the process used until now, to a service that may know it.
struct Stamped {
    inner: Arc<dyn Transport>,
    agent: UserAgent,
}

impl Transport for Stamped {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.agent.stamp(&mut request.headers);
        self.inner.send(request)
    }

    fn connect(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        self.agent.stamp(&mut request.headers);
        self.inner.connect(request)
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}
