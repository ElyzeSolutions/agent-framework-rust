//! Signs in at Google Cloud with the credentials of this machine.
//!
//! The places are the ones of the tools of Google, in this order:
//!
//! 1. the file that `GOOGLE_APPLICATION_CREDENTIALS` names,
//! 2. the file that `gcloud auth application-default login` wrote,
//! 3. the metadata server, when the program runs at Google Cloud.

mod file;
mod sign;

use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::{Environment, Secret};
use agent_framework_transport::{
    BearerToken, BoxFuture, HttpTransport, Transport, TransportError, TransportRequest,
};
use http::header::{CONTENT_TYPE, HeaderValue};
use http::{HeaderName, Method};
use serde_json::Value;
use tokio::sync::Mutex;

use file::Login;

const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const TOKEN_ADDRESS: &str = "https://oauth2.googleapis.com";
const METADATA_PATH: &str = "computeMetadata/v1/instance/service-accounts/default/token";
/// A new token comes this long before the old one ends, so no request takes a token that ends on its way.
const EARLY: Duration = Duration::from_secs(225);
const LONGEST_BODY: usize = 1024 * 1024;
/// The metadata server is on the same machine. When it is silent, there is none.
const PATIENCE: Duration = Duration::from_secs(10);

/// Credentials of Google Cloud. It keeps a token until it is old. Many requests at the same time cause one refresh.
#[derive(Clone)]
pub struct GoogleCredentials(Arc<Inner>);

struct Inner {
    environment: Environment,
    connect: Box<Connect>,
    token: Mutex<Option<Token>>,
}

type Connect = dyn Fn(&str) -> Result<Arc<dyn Transport>, TransportError> + Send + Sync;

struct Token {
    text: Arc<str>,
    /// `None` for a time so far away that the clock cannot name it.
    ends: Option<Instant>,
}

/// There is no token. The message says why and never holds a secret.
#[derive(Debug)]
pub struct CredentialsError {
    message: String,
    source: Option<Box<dyn Error + Send + Sync>>,
}

impl CredentialsError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            source: None,
        }
    }

    fn with_source(mut self, source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        self.source = Some(source.into());
        self
    }
}

impl fmt::Display for CredentialsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for CredentialsError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        let source = self.source.as_ref()?;
        Some(source.as_ref())
    }
}

impl fmt::Debug for GoogleCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GoogleCredentials")
    }
}

impl Default for GoogleCredentials {
    fn default() -> Self {
        Self::of(Environment::process())
    }
}

impl GoogleCredentials {
    /// The credentials that these variables lead to. Nothing is read before the first request.
    #[must_use]
    pub fn of(environment: Environment) -> Self {
        Self::connected(environment, |address| {
            let transport = HttpTransport::new(address)?.with_silence(PATIENCE);
            Ok(Arc::new(transport) as Arc<dyn Transport>)
        })
    }

    /// The same, but each connection to an address comes from your program, for example through a proxy.
    pub fn connected(
        environment: Environment,
        connect: impl Fn(&str) -> Result<Arc<dyn Transport>, TransportError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            environment,
            connect: Box::new(connect),
            token: Mutex::default(),
        }))
    }
}

impl BearerToken for GoogleCredentials {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn Error + Send + Sync>>> {
        Box::pin(async move {
            // The lock stays during the refresh, so all others wait for the one new token.
            let mut known = self.0.token.lock().await;
            let is_fresh = |token: &&Token| {
                let now = Instant::now();
                token.ends.is_none_or(|ends| now + EARLY < ends)
            };
            if let Some(token) = known.as_ref().filter(is_fresh) {
                return Ok(Arc::clone(&token.text));
            }
            let token = self.0.refresh().await?;
            let text = Arc::clone(&token.text);
            *known = Some(token);
            Ok(text)
        })
    }
}

impl Inner {
    async fn refresh(&self) -> Result<Token, CredentialsError> {
        let (address, request) = match file::find(&self.environment)? {
            Some(Login::Person(person)) => {
                let form = [
                    ("grant_type", "refresh_token"),
                    ("client_id", &person.client_id),
                    ("client_secret", person.client_secret.expose()),
                    ("refresh_token", person.refresh_token.expose()),
                ];
                (TOKEN_ADDRESS.to_owned(), form_request("token", &form))
            }
            Some(Login::Service(service)) => {
                let (address, path) = split(&service.token_uri)?;
                let assertion = sign::assertion(&service, SCOPE)?;
                let form = [
                    ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                    ("assertion", assertion.expose()),
                ];
                (address, form_request(&path, &form))
            }
            None => {
                let host = self.environment.get("GCE_METADATA_HOST");
                let host = host.filter(|host| !host.is_empty());
                let host = host.as_deref().unwrap_or("metadata.google.internal");
                let mut request = TransportRequest::new(Method::GET, METADATA_PATH, "");
                let name = HeaderName::from_static("metadata-flavor");
                request
                    .headers
                    .insert(name, HeaderValue::from_static("Google"));
                let token = self.ask(&format!("http://{host}"), request).await;
                return token.map_err(|error| {
                    let text = "Google Cloud credentials were not found. Run `gcloud auth application-default login`, or set \
                                GOOGLE_APPLICATION_CREDENTIALS.";
                    CredentialsError::new(text).with_source(error)
                });
            }
        };
        self.ask(&address, request).await
    }

    async fn ask(
        &self,
        address: &str,
        mut request: TransportRequest,
    ) -> Result<Token, CredentialsError> {
        let lost = |error: TransportError| {
            CredentialsError::new(format!("The request for a token of Google failed: {error}"))
                .with_source(error)
        };
        let asked = Instant::now();
        request.call.deadline = asked.checked_add(3 * PATIENCE);
        let transport = (self.connect)(address).map_err(lost)?;
        let answer = transport.send(request).await.map_err(lost)?;
        let status = answer.status;
        let body = answer.body.read(LONGEST_BODY).await.map_err(lost)?;
        // The body of an answer with a token is a secret, so no error repeats it.
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let field = |name: &str| body.get(name)?.as_str().filter(|text| !text.is_empty());
        if !status.is_success() {
            let reason = field("error_description").or_else(|| field("error"));
            let reason = reason.unwrap_or("no reason");
            let text = format!("Google gave no token: HTTP {}: {reason}", status.as_u16());
            return Err(CredentialsError::new(text));
        }
        let token = field("access_token");
        let token =
            token.ok_or_else(|| CredentialsError::new("Google answered without a token."))?;
        let seconds = body
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        Ok(Token {
            text: token.into(),
            ends: asked.checked_add(Duration::from_secs(seconds)),
        })
    }
}

/// The address and the path of a URL.
fn split(url: &str) -> Result<(String, String), CredentialsError> {
    let parts = || {
        let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
        Some((format!("https://{host}"), path.to_owned()))
    };
    parts().ok_or_else(|| {
        CredentialsError::new("The token_uri of the credentials is no https address.")
    })
}

fn form_request(path: &str, fields: &[(&str, &str)]) -> TransportRequest {
    let encoded = |text: &str| {
        percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string()
    };
    let fields = fields.iter();
    let fields: Vec<_> = fields
        .map(|(name, value)| format!("{name}={}", encoded(value)))
        .collect();
    let mut request = TransportRequest::new(Method::POST, path, fields.join("&"));
    let kind = HeaderValue::from_static("application/x-www-form-urlencoded");
    request.headers.insert(CONTENT_TYPE, kind);
    request
}

/// A field that must be there.
fn needed(json: &Value, name: &str) -> Result<String, CredentialsError> {
    let text = json
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty());
    let missing =
        || CredentialsError::new(format!("The credentials of Google have no field '{name}'."));
    text.map(str::to_owned).ok_or_else(missing)
}

fn secret(json: &Value, name: &str) -> Result<Secret, CredentialsError> {
    needed(json, name).map(Secret::from)
}
