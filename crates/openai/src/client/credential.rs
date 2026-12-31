//! Keys and tokens. Nothing here shows or keeps the value of a token.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::Secret;
use agent_framework_transport::{CredentialError, TokenCredential};

/// The scope of a token for Azure OpenAI.
pub const AZURE_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// A key: a text, or a function that gives it for each request.
#[derive(Clone)]
pub(super) enum Key {
    Text(Secret),
    Provider(Arc<dyn TokenCredential>),
}

impl Key {
    pub(super) async fn value(&self, scope: &str) -> Result<String, CredentialError> {
        match self {
            Self::Text(key) => Ok(key.expose().to_owned()),
            Self::Provider(provider) => provider.token(scope).await,
        }
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Key(***)",
            Self::Provider(_) => "Key(from a function)",
        })
    }
}
