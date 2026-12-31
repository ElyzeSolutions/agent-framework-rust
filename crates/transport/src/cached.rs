//! Tokens that are kept until they are old.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::credential::no_tenant;
use crate::{BoxFuture, CredentialError, TokenCredential};

/// A token with less time than this is replaced, when the service said nothing about it.
const EARLY: Duration = Duration::from_mins(5);
/// The most tokens that a credential keeps. A tenant can come from a request, so without a limit somebody could fill the memory.
const MOST_TOKENS: usize = 1000;

/// A token and the time that it is good for.
#[derive(Clone)]
#[non_exhaustive]
pub struct AccessToken {
    /// The token without the word `Bearer`.
    pub token: String,
    /// The service refuses the token after this time.
    pub expires_on: SystemTime,
    /// When to ask for a new one. `None`: five minutes before the end.
    pub refresh_on: Option<SystemTime>,
}

impl AccessToken {
    /// A token that is good until then. Set `refresh_on` when the service names a time for a new one.
    #[must_use]
    pub fn new(token: impl Into<String>, expires_on: SystemTime) -> Self {
        Self {
            token: token.into(),
            expires_on,
            refresh_on: None,
        }
    }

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

    /// Asks for a token for this scope in one tenant. The default is an error, because a token of another tenant is a wrong one. For a
    /// source that signs in to only one tenant, see [`OneTenant`](crate::OneTenant).
    fn fetch_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        let _ = (scope, tenant);
        Box::pin(async { Err(no_tenant()) })
    }
}

/// The scope and the tenant of a token. `None` is the tenant that the source uses by itself.
type Key = (String, Option<String>);

/// The place of one token. The lock is held while a new one is fetched.
type Slot = tokio::sync::Mutex<Option<AccessToken>>;

/// A credential that keeps its tokens until they are old. Many requests at the same time ask for one token.
///
/// Each scope in each tenant has a token of its own. A slow login of one tenant holds up no other one.
pub struct CachedCredential {
    source: Arc<dyn TokenSource>,
    slots: Mutex<HashMap<Key, Arc<Slot>>>,
}

impl CachedCredential {
    /// Keeps the tokens of this source.
    pub fn new(source: impl TokenSource + 'static) -> Self {
        Self {
            source: Arc::new(source),
            slots: Mutex::default(),
        }
    }

    /// The place of the token. All callers of one key that are here at the same time have the same place.
    fn slot(&self, key: Key) -> Arc<Slot> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = slots.get(&key) {
            return Arc::clone(slot);
        }
        while slots.len() >= MOST_TOKENS && drop_one(&mut slots) {}
        let slot = Arc::<Slot>::default();
        slots.insert(key, Arc::clone(&slot));
        slot
    }

    async fn get(&self, scope: &str, tenant: Option<&str>) -> Result<String, CredentialError> {
        let slot = self.slot((scope.to_owned(), tenant.map(str::to_owned)));
        // The lock stays during the request, so all others wait for the same token. When this future is dropped, the next one asks.
        let mut known = slot.lock().await;
        let now = SystemTime::now();
        let current = known.clone().filter(|token| !token.has_ended(now));
        if let Some(token) = current.as_ref().filter(|token| !token.is_old(now)) {
            return Ok(token.token.clone());
        }
        let new = match tenant {
            Some(tenant) => self.source.fetch_of_tenant(scope, tenant).await,
            None => self.source.fetch(scope).await,
        };
        match (new, current) {
            (Ok(token), _) => {
                let text = token.token.clone();
                *known = Some(token);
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
        Box::pin(self.get(scope, None))
    }

    fn token_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin(self.get(scope, Some(tenant)))
    }
}

/// Takes out the token that ends first, and before it a place without a token. One that somebody uses now stays. `false`: all are in use.
fn drop_one(slots: &mut HashMap<Key, Arc<Slot>>) -> bool {
    let end = |slot: &Slot| {
        let token = slot.try_lock().ok()?;
        token.as_ref().map(|token| token.expires_on)
    };
    // Only this map gives a place to somebody, and its lock is held here.
    let unused = slots
        .iter()
        .filter(|(_, slot)| Arc::strong_count(slot) == 1);
    let first = unused.min_by_key(|(_, slot)| end(slot));
    let Some(key) = first.map(|(key, _)| key.clone()) else {
        return false;
    };
    slots.remove(&key).is_some()
}

impl fmt::Debug for CachedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CachedCredential(***)")
    }
}
