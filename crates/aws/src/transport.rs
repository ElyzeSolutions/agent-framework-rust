//! A transport that adds the login of Amazon Web Services.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime};

use agent_framework_core::{Clock, Secret, SystemClock};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
    header_text, parse_http_date, secret_header,
};
use http::header::AUTHORIZATION;
use http::{StatusCode, Uri};

use crate::CredentialSource;
use crate::credentials::NoKeys;
use crate::sign::{NotSigned, Parts, Signer};

/// How a request shows who sends it.
#[derive(Clone)]
#[non_exhaustive]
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
/// The service refuses a request when the clock of this machine is wrong by some minutes. Then the transport takes the time from the
/// answer and sends the request one more time. It keeps the difference for the next requests.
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
    /// So many seconds the clock of the service is before the one of this machine.
    ahead: AtomicI64,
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
            ahead: AtomicI64::new(0),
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

    /// Adds the login. `ahead` is what the clock of this machine is wrong by.
    async fn add_login(
        &self,
        request: &mut TransportRequest,
        ahead: i64,
    ) -> Result<(), TransportError> {
        let failed = |text: &str| TransportError::new(TransportErrorKind::Credential, text);
        let source = match &self.login {
            Login::Keys(source) => source,
            Login::Bearer(key) => {
                let value = secret_header(&format!("Bearer {}", key.expose()))?;
                request.headers.insert(AUTHORIZATION, value);
                return Ok(());
            }
        };
        let found = source.credentials().await;
        let credentials = found.map_err(|error| {
            // The text of a source of the program can hold a secret. So it is only the cause.
            let text = match error.downcast_ref::<NoKeys>() {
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
            time: moved(self.clock.wall(), ahead),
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
            if request.headers.contains_key(AUTHORIZATION) {
                return self.inner.send(request).await;
            }
            let ahead = self.ahead.load(Ordering::Relaxed);
            let again = matches!(self.login, Login::Keys(_)).then(|| request.clone());
            self.add_login(&mut request, ahead).await?;
            let answer = self.inner.send(request).await?;
            let wrong = clock_error(&answer, moved(self.clock.wall(), ahead));
            let (Some(mut request), Some(more)) = (again, wrong) else {
                return Ok(answer);
            };
            // The service did nothing with the request, so it can go out again.
            drop(answer);
            let ahead = ahead.saturating_add(more);
            self.add_login(&mut request, ahead).await?;
            let answer = self.inner.send(request).await?;
            if answer.status != StatusCode::FORBIDDEN {
                self.ahead.store(ahead, Ordering::Relaxed);
            }
            Ok(answer)
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

/// By how many seconds the clock was wrong, when the service refused a request because of it.
///
/// A signature is good for 5 minutes. A smaller difference is no reason, and then the key is wrong.
fn clock_error(answer: &TransportResponse, signed: SystemTime) -> Option<i64> {
    const LEAST: i64 = 4 * 60;
    let code = header_text(&answer.headers, "x-amzn-errortype");
    let is_refused = match code {
        Some(code) => [
            "InvalidSignature",
            "SignatureDoesNotMatch",
            "RequestTimeTooSkewed",
            "RequestExpired",
            "RequestInTheFuture",
        ]
        .iter()
        .any(|name| code.contains(name)),
        // A gateway can drop the name.
        None => answer.status == StatusCode::FORBIDDEN,
    };
    if !answer.status.is_client_error() || !is_refused {
        return None;
    }
    let time = parse_http_date(header_text(&answer.headers, "date")?)?;
    let seconds = |time: Duration| i64::try_from(time.as_secs()).ok();
    let wrong = match time.duration_since(signed) {
        Ok(ahead) => seconds(ahead)?,
        Err(behind) => -seconds(behind.duration())?,
    };
    (wrong.abs() >= LEAST).then_some(wrong)
}

fn moved(time: SystemTime, seconds: i64) -> SystemTime {
    let size = Duration::from_secs(seconds.unsigned_abs());
    let moved = if seconds < 0 {
        time.checked_sub(size)
    } else {
        time.checked_add(size)
    };
    moved.unwrap_or(time)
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
