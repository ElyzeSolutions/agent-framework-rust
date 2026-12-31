//! Tokens of Microsoft Entra. Nothing here shows or keeps the value of a token.

use std::error::Error;
use std::sync::Arc;

use tokio::sync::Mutex;
use tokio::task::spawn_blocking;

use crate::{BearerToken, BoxFuture};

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

/// The token of a credential for one scope, for [`Login::with_token`](crate::Login::with_token).
pub struct ScopedToken {
    credential: Arc<dyn TokenCredential>,
    scope: &'static str,
}

impl ScopedToken {
    /// Asks this credential for this scope before each request.
    #[must_use]
    pub fn new(credential: Arc<dyn TokenCredential>, scope: &'static str) -> Self {
        Self { credential, scope }
    }
}

impl BearerToken for ScopedToken {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, CredentialError>> {
        Box::pin(async {
            let token = self.credential.token(self.scope).await?;
            if token.is_empty() {
                // The service would only say that nobody signed in.
                return Err("the credential gave an empty token".into());
            }
            Ok(token.into())
        })
    }
}

/// A credential of a function that blocks, for example one that reads a file or starts a program.
///
/// It runs on another thread, so it never holds up your async work. Calls run one after the other, also when somebody drops a request
/// while its call runs. A request that is dropped while it waits makes no call. It needs a Tokio runtime.
pub fn blocking_token<F>(give: F) -> impl TokenCredential
where
    F: Fn() -> Result<String, CredentialError> + Send + Sync + 'static,
{
    Blocking {
        give: Arc::new(give),
        turn: Arc::default(),
    }
}

struct Blocking<F> {
    give: Arc<F>,
    turn: Arc<Mutex<()>>,
}

impl<F> TokenCredential for Blocking<F>
where
    F: Fn() -> Result<String, CredentialError> + Send + Sync + 'static,
{
    fn token<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin(async {
            let turn = Arc::clone(&self.turn).lock_owned().await;
            let give = Arc::clone(&self.give);
            let call = spawn_blocking(move || {
                // The turn ends with the call and not with the request.
                let _turn = turn;
                give()
            });
            call.await?
        })
    }
}
