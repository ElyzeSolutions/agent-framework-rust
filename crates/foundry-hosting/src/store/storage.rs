//! The storage of a Foundry project: one connection for all that a host keeps there.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_transport::{Transport, TransportRequest, request_id};
use http::header::{CONTENT_TYPE, IF_MATCH};
use http::{HeaderValue, Method, StatusCode};
use serde_json::Value;

use super::{StoreError, StoreErrorKind, StoreResult};
use crate::CallId;

const LONGEST_BODY: usize = 64 * 1024 * 1024;
/// Only a read comes again after a short problem. A second write could meet the result of the first one.
const READS: u32 = 3;
const PAUSE: Duration = Duration::from_millis(200);

/// The connection to the storage of a Foundry project. A clone is the same connection.
#[derive(Clone)]
pub struct ProjectStorage(Arc<dyn Transport>);

impl fmt::Debug for ProjectStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProjectStorage")
    }
}

/// One request to the storage.
#[derive(Default)]
pub struct StorageRequest<'a> {
    /// The path behind `storage/`. Its parts must be safe for an address.
    pub path: String,
    /// More of the query: `&name=value`, encoded already.
    pub query: String,
    /// The JSON to send.
    pub body: Option<Value>,
    /// The call of the service that this request belongs to. The storage finds the user with it.
    pub call: Option<&'a CallId>,
    /// Writes only when nobody changed the value.
    pub if_match: Option<&'a str>,
}

/// The path can have the name of a person or of a conversation in it.
impl fmt::Debug for StorageRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StorageRequest")
    }
}

impl<'a> StorageRequest<'a> {
    /// A request without a body.
    pub fn new(path: impl Into<String>, call: Option<&'a CallId>) -> Self {
        Self {
            path: path.into(),
            call,
            ..Self::default()
        }
    }

    /// Adds JSON.
    #[must_use]
    pub fn with_body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }

    fn prepare(&self, method: &Method) -> Result<TransportRequest, Failed> {
        let invalid = |text: &str| Failed::Final(StoreError::new(StoreErrorKind::Invalid, text));
        let path = format!("storage/{}?api-version=v1{}", self.path, self.query);
        let body = self.body.as_ref().map(Value::to_string);
        let has_body = body.is_some();
        let mut request = TransportRequest::new(method.clone(), path, body.unwrap_or_default());
        if has_body {
            let json = HeaderValue::from_static("application/json; charset=utf-8");
            request.headers.insert(CONTENT_TYPE, json);
        }
        if let Some(call) = self.call {
            let header = call.header();
            let (name, value) =
                header.ok_or_else(|| invalid("The id of the call cannot be a header."))?;
            request.headers.insert(name, value);
        }
        if let Some(etag) = self.if_match {
            let etag = HeaderValue::from_str(etag);
            let etag = etag.map_err(|_| invalid("The mark of the value cannot be a header."))?;
            request.headers.insert(IF_MATCH, etag);
        }
        Ok(request)
    }
}

impl ProjectStorage {
    /// Uses this connection. Its address is the one of the project, and it adds the login for the scope `https://ai.azure.com/.default`.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self(transport)
    }

    /// Connects to the project of these settings.
    ///
    /// # Errors
    ///
    /// The address of the project is missing or wrong.
    #[cfg(feature = "reqwest")]
    pub fn connect(
        config: &crate::HostConfig,
        credential: Arc<dyn agent_framework_transport::TokenCredential>,
    ) -> agent_framework_core::types::Result<Self> {
        use agent_framework_core::Settings;
        use agent_framework_core::telemetry::UserAgent;
        use agent_framework_transport::{HttpTransport, Login, ScopedToken};

        use crate::config::wrong;

        let endpoint = config.project_endpoint.trim_end_matches('/');
        let endpoint = endpoint.strip_suffix("/storage").unwrap_or(endpoint);
        if endpoint.is_empty() {
            return Err(wrong(
                "The 'FOUNDRY_PROJECT_ENDPOINT' environment variable is required. In hosted environments, the Azure AI Foundry \
                 platform must set this variable.",
            ));
        }
        let http = HttpTransport::new(endpoint).map_err(|error| {
            wrong(format!(
                "The storage of the project cannot connect: {error}"
            ))
            .with_source(error)
        })?;
        let token = ScopedToken::new(credential, "https://ai.azure.com/.default");
        let mut headers = http::HeaderMap::new();
        UserAgent::new(&Settings::new("")).add_to(&mut headers);
        let login = Login::new(Arc::new(http), headers).with_token(Arc::new(token));
        Ok(Self::new(Arc::new(login)))
    }

    /// Sends a request and reads the JSON of the answer. A read comes again after a short problem.
    ///
    /// # Errors
    ///
    /// The storage refuses the request or gives no answer. The error has no part of the path, of a value or of the answer.
    pub async fn send(&self, method: Method, request: &StorageRequest<'_>) -> StoreResult<Value> {
        let tries = if method == Method::GET { READS } else { 1 };
        let mut pause = PAUSE;
        for _ in 1..tries {
            match self.send_once(&method, request).await {
                Err(Failed::Short(error)) => {
                    // Safe in a log: `error` has no part of the path, of a value or of the answer.
                    tracing::debug!(%error, "the storage has a problem, so the read comes again");
                }
                other => return other.map_err(Failed::error),
            }
            tokio::time::sleep(pause).await;
            pause *= 4;
        }
        let last = self.send_once(&method, request).await;
        last.map_err(Failed::error)
    }

    async fn send_once(
        &self,
        method: &Method,
        request: &StorageRequest<'_>,
    ) -> Result<Value, Failed> {
        let request = request.prepare(method)?;
        let answer = self.0.send(request).await;
        // The path has the key in it, and the key can belong to a person. So no text of an error has the path.
        let answer = answer.map_err(|error| {
            Failed::Short(StoreError::new(
                StoreErrorKind::Unavailable,
                format!("The Foundry storage gave no answer: {error}"),
            ))
        })?;
        let (status, headers) = (answer.status, answer.headers);
        let body = answer.body.read(LONGEST_BODY).await;
        if !status.is_success() {
            let id = request_id(&headers).unwrap_or("none");
            return Err(refused(status, id));
        }
        let body = body.map_err(|error| {
            let text = format!("The answer of the Foundry storage broke off: {error}");
            Failed::Short(StoreError::new(StoreErrorKind::Unavailable, text))
        })?;
        if body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&body).map_err(|_| Failed::Final(no_form()))
    }
}

/// An error, and whether the same read can work a moment later.
enum Failed {
    Short(StoreError),
    Final(StoreError),
}

impl Failed {
    fn error(self) -> StoreError {
        match self {
            Self::Short(error) | Self::Final(error) => error,
        }
    }
}

/// The body of a refusal can repeat a part of the value, so it goes nowhere.
fn refused(status: StatusCode, id: &str) -> Failed {
    let kind = match status {
        StatusCode::NOT_FOUND => StoreErrorKind::NotFound,
        StatusCode::CONFLICT => StoreErrorKind::Exists,
        StatusCode::PRECONDITION_FAILED => StoreErrorKind::Changed,
        StatusCode::BAD_REQUEST => StoreErrorKind::Invalid,
        _ => StoreErrorKind::Unavailable,
    };
    let text = format!(
        "Foundry storage request failed with HTTP {} (request id {id}).",
        status.as_u16()
    );
    let error = StoreError::new(kind, text);
    if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
        Failed::Short(error)
    } else {
        Failed::Final(error)
    }
}

/// An answer with another form.
#[must_use]
pub(super) fn no_form() -> StoreError {
    let text = "The Foundry storage answered with something that this version cannot read.";
    StoreError::new(StoreErrorKind::Unavailable, text)
}
