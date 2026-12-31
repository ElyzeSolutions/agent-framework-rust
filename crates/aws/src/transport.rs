//! A transport that adds the login of Amazon Web Services.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::{Clock, Secret, SystemClock};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::header::AUTHORIZATION;
use http::{HeaderValue, Uri};

use crate::CredentialSource;
use crate::credentials::NoVariable;
use crate::sign::{NotSigned, Parts, Signer};

/// How a request shows who sends it.
#[derive(Clone)]
pub enum Login {
    /// A signature with keys.
    Keys(Arc<dyn CredentialSource>),
    /// An API key of the service, as a bearer token. Nothing is signed.
    Bearer(Secret),
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keys(_) => "Login::Keys(***)",
            Self::Bearer(_) => "Login::Bearer(***)",
        })
    }
}

/// Signs each request and sends it with another transport.
///
/// A signature is valid for a few minutes. So put retries around this transport and not into it: then each try has a new one.
///
/// When a request has an `Authorization` header already, that one stays and nothing is signed.
pub struct SigningTransport {
    inner: Arc<dyn Transport>,
    region: String,
    service: String,
    host: String,
    /// The path of the address, without a slash at the end.
    folder: String,
    login: Login,
    clock: Arc<dyn Clock>,
}

impl SigningTransport {
    /// Signs for Amazon Bedrock. `address` is the one that `inner` sends to, for example
    /// `https://bedrock-runtime.us-east-1.amazonaws.com`.
    ///
    /// # Errors
    ///
    /// The address is not the URL of a server.
    pub fn new(
        inner: Arc<dyn Transport>,
        address: &str,
        region: impl Into<String>,
        login: Login,
    ) -> Result<Self, TransportError> {
        let (host, folder) = place(address).ok_or_else(|| {
            let text = "the address of the service is not a URL that can be signed";
            TransportError::new(TransportErrorKind::Other, text)
        })?;
        Ok(Self {
            inner,
            region: region.into(),
            service: "bedrock".to_owned(),
            host,
            folder,
            login,
            clock: Arc::new(SystemClock),
        })
    }

    /// Signs for another service. This is its name in a signature.
    #[must_use]
    pub fn with_service(mut self, service: impl Into<String>) -> Self {
        self.service = service.into();
        self
    }

    /// Uses another clock, for tests.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    async fn add_login(&self, request: &mut TransportRequest) -> Result<(), TransportError> {
        let failed = |text: &str| TransportError::new(TransportErrorKind::Credential, text);
        let source = match &self.login {
            Login::Keys(source) => source,
            Login::Bearer(key) => {
                let value = HeaderValue::from_str(&format!("Bearer {}", key.expose()));
                let mut value =
                    value.map_err(|_| failed("the key has a letter that a header cannot have"))?;
                value.set_sensitive(true);
                request.headers.insert(AUTHORIZATION, value);
                return Ok(());
            }
        };
        let found = source.credentials().await;
        let credentials = found.map_err(|error| {
            // The text of a source of the program can hold a secret. So it is only the cause.
            let text = match error.downcast_ref::<NoVariable>() {
                Some(own) => format!("there are no AWS credentials: {own}"),
                None => "there are no AWS credentials".to_owned(),
            };
            failed(&text).with_source(error)
        })?;
        let signer = Signer {
            credentials: &credentials,
            region: &self.region,
            service: &self.service,
            host: &self.host,
            time: self.clock.wall(),
        };
        let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
        let parts = Parts {
            method: &request.method,
            path: &format!("{}/{path}", self.folder),
            query,
            body: &request.body,
        };
        let signed = signer.sign(&parts, &mut request.headers);
        signed.map_err(|NotSigned(why)| failed(&format!("the request cannot be signed: {why}")))
    }
}

impl Transport for SigningTransport {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            if !request.headers.contains_key(AUTHORIZATION) {
                self.add_login(&mut request).await?;
            }
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

/// The host as an HTTP client writes it, and the path.
fn place(address: &str) -> Option<(String, String)> {
    let address: Uri = address.parse().ok()?;
    let usual = match address.scheme_str()? {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let host = address.host()?.to_ascii_lowercase();
    let host = match address.port_u16() {
        Some(port) if port != usual => format!("{host}:{port}"),
        _ => host,
    };
    Some((host, address.path().trim_end_matches('/').to_owned()))
}
