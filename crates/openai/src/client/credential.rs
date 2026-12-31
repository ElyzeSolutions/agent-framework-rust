//! Keys and tokens. Nothing here shows or keeps the value of a token.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::Secret;
use agent_framework_transport::BoxFuture;

/// The scope of a token for Azure OpenAI.
pub const AZURE_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// Why there is no token.
pub type CredentialError = Box<dyn Error + Send + Sync>;

/// Gives a token for each request. The client keeps none of them, so keep a token yourself until it is old.
pub trait TokenCredential: Send + Sync {
    /// Returns a token for this scope, without the word `Bearer`.
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>>;
}

impl<T: TokenCredential + ?Sized> TokenCredential for Arc<T> {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        (**self).token(scope)
    }
}

struct FromFn<F>(F);

impl<F, B> TokenCredential for FromFn<F>
where
    F: Fn() -> B + Send + Sync,
    B: Future<Output = Result<String, CredentialError>> + Send + 'static,
{
    fn token<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin((self.0)())
    }
}

/// A credential of an async function that knows its scope itself. It also works for a key that changes.
pub fn token_from<F, B>(give: F) -> impl TokenCredential
where
    F: Fn() -> B + Send + Sync,
    B: Future<Output = Result<String, CredentialError>> + Send + 'static,
{
    FromFn(give)
}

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
