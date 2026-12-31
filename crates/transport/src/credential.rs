//! Tokens of Microsoft Entra. Nothing here shows or keeps the value of a token.

use std::error::Error;
use std::sync::Arc;

use crate::BoxFuture;

/// Why there is no token.
pub type CredentialError = Box<dyn Error + Send + Sync>;

/// Gives a token for each request. The clients keep none of them, so keep a token yourself until it is old.
pub trait TokenCredential: Send + Sync {
    /// Returns a token for this scope, without the word `Bearer`.
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>>;

    /// Returns a token for this scope in one tenant. A credential that knows only one tenant needs no code for it: the default asks
    /// for a token of that tenant.
    fn token_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<String, CredentialError>> {
        let _ = tenant;
        self.token(scope)
    }
}

impl<T: TokenCredential + ?Sized> TokenCredential for Arc<T> {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        (**self).token(scope)
    }

    fn token_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<String, CredentialError>> {
        (**self).token_of_tenant(scope, tenant)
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
