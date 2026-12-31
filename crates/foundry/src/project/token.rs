//! Tokens that are kept until they are old.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use agent_framework_openai::client::{CredentialError, TokenCredential};
use agent_framework_transport::BoxFuture;
use tokio::sync::Mutex;

/// A token with less time than this is replaced, when the service said nothing about it.
const EARLY: Duration = Duration::from_mins(5);

/// A token and the time that it is good for.
#[derive(Clone)]
pub struct AccessToken {
    /// The token without the word `Bearer`.
    pub token: String,
    /// The service refuses the token after this time.
    pub expires_on: SystemTime,
    /// When to ask for a new one. `None`: five minutes before the end.
    pub refresh_on: Option<SystemTime>,
}

impl AccessToken {
    fn is_old(&self, now: SystemTime) -> bool {
        let early = || {
            now.checked_add(EARLY)
                .is_none_or(|soon| soon >= self.expires_on)
        };
        self.has_ended(now) || self.refresh_on.map_or_else(early, |time| time <= now)
    }

    fn has_ended(&self, now: SystemTime) -> bool {
        self.expires_on <= now
    }
}

/// The token is not shown.
impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessToken")
            .field("expires_on", &self.expires_on)
            .field("refresh_on", &self.refresh_on)
            .finish_non_exhaustive()
    }
}

/// Gets a new token, for example from Entra ID.
pub trait TokenSource: Send + Sync {
    /// Asks for a token for this scope.
    fn fetch<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<AccessToken, CredentialError>>;
}

/// A credential that keeps its token until it is old. Many requests at the same time ask for one token.
pub struct CachedCredential {
    source: Arc<dyn TokenSource>,
    /// One token for one scope. A project never uses a second scope.
    known: Mutex<Option<(String, AccessToken)>>,
}

impl CachedCredential {
    /// Keeps the tokens of this source.
    pub fn new(source: impl TokenSource + 'static) -> Self {
        Self {
            source: Arc::new(source),
            known: Mutex::new(None),
        }
    }

    async fn get(&self, scope: &str) -> Result<String, CredentialError> {
        // The lock stays during the request, so all others wait for the same token. When this future is dropped, the next one asks.
        let mut known = self.known.lock().await;
        let now = SystemTime::now();
        let current = known
            .as_ref()
            .filter(|(known, token)| known == scope && !token.has_ended(now))
            .map(|(_, token)| token.clone());
        if let Some(token) = current.as_ref().filter(|token| !token.is_old(now)) {
            return Ok(token.token.clone());
        }
        match (self.source.fetch(scope).await, current) {
            (Ok(token), _) => {
                let text = token.token.clone();
                *known = Some((scope.to_owned(), token));
                Ok(text)
            }
            // The old token still works, so a short failure of the login service stops nobody.
            (Err(_), Some(token)) => {
                tracing::warn!("there is no new access token yet, so the old one is used");
                Ok(token.token)
            }
            (Err(error), None) => Err(error),
        }
    }
}

impl TokenCredential for CachedCredential {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin(self.get(scope))
    }
}

impl fmt::Debug for CachedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CachedCredential(***)")
    }
}
