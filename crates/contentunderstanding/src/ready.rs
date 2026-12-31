//! Clients with the ready transport.

use std::error::Error as StdError;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Settings;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{BearerToken, BoxFuture, HttpTransport, TokenCredential};
use http::{HeaderMap, HeaderName, HeaderValue};

use crate::ContentUnderstandingClient;

const SCOPE: &str = "https://cognitiveservices.azure.com/.default";
/// The longest silence of the service. It answers each request fast, also while it works on a file.
const SILENCE: Duration = Duration::from_mins(2);

/// Asks for the token of the service.
struct Token<C>(C);

impl<C: TokenCredential> BearerToken for Token<C> {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn StdError + Send + Sync>>> {
        Box::pin(async { self.0.token(SCOPE).await.map(Arc::from) })
    }
}

impl ContentUnderstandingClient {
    /// Talks to this endpoint with the key of the resource.
    ///
    /// # Errors
    ///
    /// The endpoint is not a URL, or the key is empty or has letters that a header cannot have.
    pub fn with_key(endpoint: &str, api_key: &str) -> Result<Self> {
        let key = api_key.trim();
        if key.is_empty() {
            let text = "Azure credential is required: give an API key, or use a token credential.";
            return Err(Error::new(ErrorKind::SettingNotFound, text));
        }
        let mut key = HeaderValue::from_str(key).map_err(|_| {
            let text =
                "The API key of Azure Content Understanding has letters that are not possible.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        key.set_sensitive(true);
        let name = HeaderName::from_static("ocp-apim-subscription-key");
        let headers = HeaderMap::from_iter([(name, key)]);
        Ok(Self::new(transport(endpoint)?.with_headers(headers)))
    }

    /// Talks to this endpoint with tokens of Microsoft Entra.
    ///
    /// # Errors
    ///
    /// The endpoint is not a URL.
    pub fn with_token(endpoint: &str, credential: impl TokenCredential + 'static) -> Result<Self> {
        Ok(Self::new(
            transport(endpoint)?.with_token(Token(credential)),
        ))
    }

    /// Talks to the endpoint of the setting `endpoint`. With the prefix `AZURE_CONTENTUNDERSTANDING_` it is
    /// `AZURE_CONTENTUNDERSTANDING_ENDPOINT`, as in the Python version.
    ///
    /// # Errors
    ///
    /// The endpoint is missing or not a URL.
    pub fn from_settings(
        settings: &Settings,
        credential: impl TokenCredential + 'static,
    ) -> Result<Self> {
        let endpoint: String = settings.required("endpoint", None)?;
        Self::with_token(&endpoint, credential)
    }
}

fn transport(endpoint: &str) -> Result<HttpTransport> {
    let transport = HttpTransport::new(endpoint.trim()).map_err(|error| {
        let text = "The endpoint of Azure Content Understanding is not possible.";
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })?;
    Ok(transport.with_silence(SILENCE))
}
