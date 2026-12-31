//! Tokens of Microsoft Entra for a model in Foundry.

use std::sync::Arc;

use agent_framework_transport::{BearerToken, BoxFuture, CredentialError, TokenCredential};
use tokio::sync::Mutex;
use tokio::task::spawn_blocking;

/// The scope of a token for a model in Foundry.
pub const FOUNDRY_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// Asks a credential for the token of each request.
pub(crate) struct EntraToken(pub(crate) Arc<dyn TokenCredential>);

impl BearerToken for EntraToken {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, CredentialError>> {
        Box::pin(async {
            let token = self.0.token(FOUNDRY_SCOPE).await?;
            if token.is_empty() {
                return Err("The Microsoft Entra ID credential gave an empty token.".into());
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
