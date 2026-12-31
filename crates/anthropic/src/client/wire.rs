//! Adds the credentials and the headers of the client to each request.

use std::sync::Arc;

use agent_framework_aws::SigningTransport;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{
    BearerToken, BoxFuture, Login as SignedIn, Transport, TransportError, TransportErrorKind,
    TransportRequest, TransportResponse,
};
use http::header::{AUTHORIZATION, HeaderName};
use http::{HeaderMap, Uri};

/// A key: a fixed text, or a function that gives it for each request.
pub(super) type Key = Arc<dyn BearerToken>;

/// How the client shows the service who it is.
pub(super) enum Login {
    /// A key, in each of these headers.
    Key(Key, &'static [&'static str]),
    /// `Authorization: Bearer ...`
    Bearer(Key),
    /// The login of Amazon for this region.
    Aws(agent_framework_aws::Login, String),
    /// There are no credentials, and this is why.
    Missing(&'static str),
}

/// A connection with a login.
pub(super) struct Wire {
    headers: HeaderMap,
    /// Sends a request as it is.
    inner: Arc<dyn Transport>,
    /// Adds the credentials and sends the request with `inner`. Without credentials, this is why.
    signed_in: Result<Arc<dyn Transport>, &'static str>,
}

impl Wire {
    pub(super) fn new(
        inner: Arc<dyn Transport>,
        headers: HeaderMap,
        login: Login,
        address: &str,
    ) -> Result<Self> {
        address.parse::<Uri>().map_err(not_a_url)?;
        let plain = || SignedIn::new(Arc::clone(&inner), HeaderMap::new());
        let signed_in: Arc<dyn Transport> = match login {
            Login::Key(key, names) => {
                let names = names.iter().copied().map(HeaderName::from_static);
                Arc::new(plain().with_key(names, key))
            }
            Login::Bearer(key) => Arc::new(plain().with_token(key)),
            Login::Aws(login, region) => {
                let signer = SigningTransport::new(Arc::clone(&inner), address, region, login);
                Arc::new(signer.map_err(not_a_url)?)
            }
            Login::Missing(why) => {
                return Ok(Self {
                    headers,
                    inner,
                    signed_in: Err(why),
                });
            }
        };
        Ok(Self {
            headers,
            inner,
            signed_in: Ok(signed_in),
        })
    }
}

fn not_a_url(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    let text = "The address of the service is not a URL.";
    Error::new(ErrorKind::InvalidValue, text).with_source(error)
}

impl Transport for Wire {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let mut headers = self.headers.clone();
            headers.extend(std::mem::take(&mut request.headers));
            request.headers = headers;
            // Credentials of the program for this service win, in each of the headers that a platform reads.
            let has = |name: &str| request.headers.contains_key(name);
            if has(AUTHORIZATION.as_str()) || has("x-api-key") || has("api-key") {
                return self.inner.send(request).await;
            }
            match &self.signed_in {
                Ok(signed_in) => signed_in.send(request).await,
                Err(why) => Err(TransportError::new(TransportErrorKind::Credential, *why)),
            }
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}
