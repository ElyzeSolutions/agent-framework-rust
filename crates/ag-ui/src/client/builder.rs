//! What a program says about the way to a server.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_transport::{BearerToken, HeaderNames, Login, Transport, TransportError};
use http::HeaderMap;

use super::connection::split;
use super::{AgUiChatClient, AgUiConnection};

/// The longest silence of a server when nobody chose one.
const SILENCE: Duration = Duration::from_mins(1);

/// Makes an [`AgUiChatClient`].
pub struct AgUiChatClientBuilder {
    endpoint: String,
    headers: HeaderMap,
    token: Option<Arc<dyn BearerToken>>,
    transport: Option<Arc<dyn Transport>>,
    silence: Duration,
    max_answer: Option<usize>,
}

impl AgUiChatClientBuilder {
    pub(super) fn new(endpoint: String) -> Self {
        Self {
            endpoint,
            headers: HeaderMap::new(),
            token: None,
            transport: None,
            silence: SILENCE,
            max_answer: None,
        }
    }

    /// Headers for each request.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }

    /// Signs in with a bearer token.
    #[must_use]
    pub fn token(mut self, token: impl BearerToken + 'static) -> Self {
        self.token = Some(Arc::new(token));
        self
    }

    /// Sends through a transport of your program, for example with a limit for parallel requests.
    ///
    /// The transport knows the folder of the address. It gets the last part as the path, see [`AgUiConnection::new`].
    #[must_use]
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.transport = Some(Arc::new(transport));
        self
    }

    /// The longest silence of the server before the request fails. The default is one minute. A server of this crate sends a sign of
    /// life each 15 seconds. It does not count for a transport of your program.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.silence = silence;
        self
    }

    /// The most bytes of one answer, see [`AgUiConnection::max_answer`]. The default is 256 MiB.
    #[must_use]
    pub fn max_answer(mut self, bytes: usize) -> Self {
        self.max_answer = Some(bytes);
        self
    }

    /// Makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// The address is not a URL, or there is no transport.
    pub fn build(self) -> Result<AgUiChatClient> {
        let endpoint = self.endpoint.trim_end_matches('/');
        let inner = match self.transport {
            Some(transport) => transport,
            None => connect(split(endpoint).0, self.silence).map_err(|error| {
                let text = format!("The client cannot connect: {error}");
                Error::new(ErrorKind::InvalidValue, text).with_source(error)
            })?,
        };
        let mut login = Login::new(inner, self.headers);
        if let Some(token) = self.token {
            login = login.with_token(token);
        }
        let mut connection = AgUiConnection::new(endpoint, login);
        if let Some(bytes) = self.max_answer {
            connection = connection.max_answer(bytes);
        }
        Ok(AgUiChatClient::new(connection))
    }
}

/// A header can be a key, so only the names are shown.
impl fmt::Debug for AgUiChatClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgUiChatClientBuilder")
            .field("endpoint", &ShownUri(&self.endpoint))
            .field("headers", &HeaderNames(&self.headers))
            .field("silence", &self.silence)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "reqwest")]
fn connect(address: &str, silence: Duration) -> Result<Arc<dyn Transport>, TransportError> {
    let transport = agent_framework_transport::HttpTransport::new(address)?;
    Ok(Arc::new(transport.with_silence(silence)))
}

#[cfg(not(feature = "reqwest"))]
fn connect(_: &str, _: Duration) -> Result<Arc<dyn Transport>, TransportError> {
    let kind = agent_framework_transport::TransportErrorKind::Other;
    let text = "the feature `reqwest` is off, so the client needs a transport";
    Err(TransportError::new(kind, text))
}
