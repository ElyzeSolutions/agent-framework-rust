//! The credentials and the headers of the client.

use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_transport::{
    BearerToken, Login as SharedLogin, PRODUCT_SWITCH, ScopedToken, TokenCredential, Transport,
    name_product,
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
}

impl Login {
    pub(super) fn new(
        mut headers: HeaderMap,
        key: Option<Key>,
        scheme: Scheme,
        settings: &Settings,
    ) -> Self {
        name_product(&mut headers, settings.text(PRODUCT_SWITCH).as_deref());
        Self {
            headers,
            key,
            scheme,
        }
    }

    /// A connection with this login. A value of the program for the same header wins.
    pub(super) fn over(self, inner: Arc<dyn Transport>) -> Arc<dyn Transport> {
        let login = SharedLogin::new(inner, self.headers);
        Arc::new(match (self.key, self.scheme) {
            (None, _) => login,
            (Some(key), Scheme::Bearer) => login.with_token(key),
            (Some(key), Scheme::ApiKey) => {
                login.with_key([HeaderName::from_static("api-key")], key)
            }
        })
    }
}
