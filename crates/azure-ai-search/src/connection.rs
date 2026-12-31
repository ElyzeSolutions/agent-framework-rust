//! The connection to one service.

use std::fmt;
use std::sync::Arc;

use agent_framework_transport::{BearerToken, HttpTransport, Transport};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::http::{Call, JsonService, Reply, ServiceError};
use http::{HeaderMap, HeaderName, HeaderValue, Method};
use serde_json::Value;

use crate::version::{ApiVersion, Preview};
use crate::{AzureSearchSettings, STORE};

/// The scope of a token for a search service.
pub const SEARCH_SCOPE: &str = "https://search.azure.com/.default";

const PREFER: HeaderName = HeaderName::from_static("prefer");
const IDENTITY: HeaderName = HeaderName::from_static("x-ms-query-source-authorization");
/// The service answers 503 when it has too much to do.
const RETRIES: u32 = 3;

/// A connection to one Azure AI Search service. A clone is the same connection.
///
/// ```no_run
/// use agent_framework_azure_ai_search::{AzureSearchSettings, SearchConnection};
///
/// let settings = AzureSearchSettings::new()
///     .endpoint("https://example.search.windows.net")
///     .api_key("the key");
/// let connection = SearchConnection::with_key(&settings)?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Clone)]
pub struct SearchConnection {
    service: JsonService,
    version: ApiVersion,
    identity: Option<Arc<dyn BearerToken>>,
}

impl fmt::Debug for SearchConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchConnection")
            .field("service", &self.service)
            .field("version", &self.version)
            .field("has_identity", &self.identity.is_some())
            .finish_non_exhaustive()
    }
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

fn address(settings: &AzureSearchSettings) -> Result<HttpTransport> {
    let missing = || {
        Error::new(
            ErrorKind::SettingNotFound,
            "Azure AI Search needs an endpoint: set it, or set AZURE_SEARCH_ENDPOINT.",
        )
    };
    let endpoint = settings.endpoint.as_deref().map(str::trim);
    let endpoint = endpoint
        .filter(|endpoint| !endpoint.is_empty())
        .ok_or_else(missing)?;
    if !endpoint.starts_with("https://") && !endpoint.starts_with("http://") {
        return Err(wrong("The endpoint of Azure AI Search is not a URL."));
    }
    HttpTransport::new(endpoint)
        .map_err(|error| wrong("The Azure AI Search service cannot be used.").with_source(error))
}

impl SearchConnection {
    /// Connects with the key of the settings. It sends nothing yet.
    ///
    /// # Errors
    ///
    /// The endpoint or the key is missing or cannot be used.
    pub fn with_key(settings: &AzureSearchSettings) -> Result<Self> {
        let transport = address(settings)?;
        let key = settings.api_key.as_ref().ok_or_else(|| {
            Error::new(
                ErrorKind::SettingNotFound,
                "Azure AI Search needs an API key or a token: set the key, or set AZURE_SEARCH_API_KEY.",
            )
        })?;
        let key = HeaderValue::from_str(key.expose());
        let mut key = key.map_err(|error| {
            wrong("The key for Azure AI Search has a letter that a header cannot have.")
                .with_source(error)
        })?;
        key.set_sensitive(true);
        let headers = HeaderMap::from_iter([(HeaderName::from_static("api-key"), key)]);
        Ok(Self::over(transport.with_headers(headers)))
    }

    /// Connects with tokens of Microsoft Entra for the scope [`SEARCH_SCOPE`]. A key in the settings is not used. It sends nothing yet.
    ///
    /// # Errors
    ///
    /// The endpoint is missing or cannot be used.
    pub fn with_token(
        settings: &AzureSearchSettings,
        token: impl BearerToken + 'static,
    ) -> Result<Self> {
        Ok(Self::over(address(settings)?.with_token(token)))
    }

    /// Uses a transport of the program. It knows the address and the credential.
    pub fn over(transport: impl Transport + 'static) -> Self {
        Self {
            service: JsonService::new(STORE, Arc::new(transport)).with_retries(RETRIES),
            version: ApiVersion::default(),
            identity: None,
        }
    }

    /// Chooses the version of the interface, for example `2026-08-01-preview` for functions that only a preview version has.
    #[must_use]
    pub fn api_version(mut self, version: ApiVersion) -> Self {
        self.version = version;
        self
    }

    /// Reads in the name of a person: the service shows only documents that this person may see. The token has the scope
    /// [`SEARCH_SCOPE`]. It needs a preview version, and a connection of its own for each person.
    #[must_use]
    pub fn for_person(mut self, token: impl BearerToken + 'static) -> Self {
        self.identity = Some(Arc::new(token));
        self
    }

    /// The version of the interface.
    #[must_use]
    pub fn version(&self) -> &ApiVersion {
        &self.version
    }

    /// Checks that the version has all of these.
    pub(crate) fn require(&self, previews: &[Preview]) -> Result<()> {
        previews
            .iter()
            .try_for_each(|preview| self.version.require(*preview))
    }

    pub(crate) async fn send(&self, call: Call) -> Result<Reply, ServiceError> {
        self.service
            .send(call.query("api-version", &self.version))
            .await
    }

    /// Reads a resource. `None`: it is not there.
    pub(crate) async fn read(&self, path: String) -> Result<Option<Value>, ServiceError> {
        match self.send(Call::new(Method::GET, path)).await {
            Ok(reply) => Ok(Some(reply.body)),
            Err(error) if error.status() == Some(404) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Makes a resource, or replaces it.
    pub(crate) async fn put(&self, path: String, body: Value) -> Result<(), ServiceError> {
        // The service wants this header with each PUT.
        let prefer = HeaderValue::from_static("return=representation");
        let call = Call::new(Method::PUT, path).header(PREFER, prefer);
        self.send(call.body(body)).await.map(drop)
    }

    /// Deletes a resource. It is no error when it is not there.
    pub(crate) async fn delete(&self, path: String) -> Result<(), ServiceError> {
        match self.send(Call::new(Method::DELETE, path)).await {
            Err(error) if error.status() != Some(404) => Err(error),
            _ => Ok(()),
        }
    }

    /// Adds the person to a read. It asks for the token, so the caller checks the request before.
    pub(crate) async fn identify(&self, call: Call) -> Result<Call> {
        let Some(identity) = &self.identity else {
            return Ok(call);
        };
        self.version.require(Preview::QueryIdentity)?;
        let token = identity.token().await.map_err(|error| {
            Error::new(
                ErrorKind::Integration,
                "There is no token for the person who reads.",
            )
            .with_source(error)
        })?;
        if token.is_empty() {
            return Err(wrong(
                "The credential of the person gave an empty authorization token.",
            ));
        }
        let token = HeaderValue::from_str(&token);
        let mut token = token.map_err(|error| {
            wrong("The token of the person has a letter that a header cannot have.")
                .with_source(error)
        })?;
        token.set_sensitive(true);
        Ok(call.header(IDENTITY, token))
    }
}

pub(crate) fn invalid(what: &str) -> ServiceError {
    ServiceError::invalid(STORE, what)
}

/// The path of a named resource, such as `indexes('hotels')`. The name was checked with [`check_name`].
pub(crate) fn path(kind: &str, name: &str) -> String {
    format!("{kind}('{name}')")
}

/// The letters that names of the service can have. They also keep a name in its place in a path. The service has more rules.
pub(crate) fn check_name(name: &str) -> Result<()> {
    let fits = |letter: u8| letter.is_ascii_alphanumeric() || matches!(letter, b'-' | b'_');
    if name.is_empty() || name.len() > 128 || !name.bytes().all(fits) {
        return Err(wrong(
            "A name in Azure AI Search must have 1 to 128 ASCII letters, digits, '-' or '_'.",
        ));
    }
    Ok(())
}
