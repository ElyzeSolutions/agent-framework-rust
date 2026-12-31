//! One way to sign in.

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use agent_framework_core::BoxFuture;
use agent_framework_transport::{AccessToken, CredentialError, TokenSource};
use azure_core::credentials::TokenCredential;
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::failure::Failure;

/// How long the service for managed identities has to answer when nobody knows if the program runs in Azure.
const LOOK: Duration = Duration::from_secs(1);

pub(crate) type Made = Result<Arc<dyn TokenCredential>, Failure>;
/// Makes the credential of the library. It gets the tenant when the caller chose one.
type Make = Box<dyn Fn(Option<&str>) -> Made + Send + Sync>;

/// One way to sign in. The library makes the request, and this type knows for which tenant, for how long, and what an error means.
pub(crate) struct Source {
    pub(crate) name: &'static str,
    make: Make,
    /// The one for the usual tenant. The library keeps things in it, for example the connection.
    usual: OnceLock<Arc<dyn TokenCredential>>,
    /// Each error means that a chain goes on: nobody signed in with `az` on this computer.
    is_missing_on_error: bool,
    limit: Option<Duration>,
    /// Who must take a connection before the first request.
    look_at: Option<SocketAddr>,
}

impl Source {
    pub(crate) fn new(
        name: &'static str,
        make: impl Fn(Option<&str>) -> Made + Send + Sync + 'static,
    ) -> Self {
        Self {
            name,
            make: Box::new(make),
            usual: OnceLock::new(),
            is_missing_on_error: false,
            limit: None,
            look_at: None,
        }
    }

    /// A chain goes on after each error of this one.
    pub(crate) const fn optional(mut self) -> Self {
        self.is_missing_on_error = true;
        self
    }

    pub(crate) const fn limit(mut self, limit: Duration) -> Self {
        self.limit = Some(limit);
        self
    }

    pub(crate) const fn look_at(mut self, address: Option<SocketAddr>) -> Self {
        self.look_at = address;
        self
    }

    fn credential(&self, tenant: Option<&str>) -> Made {
        if tenant.is_some() {
            return (self.make)(tenant);
        }
        if let Some(known) = self.usual.get() {
            return Ok(Arc::clone(known));
        }
        let new = (self.make)(None)?;
        Ok(Arc::clone(self.usual.get_or_init(|| new)))
    }

    async fn get(&self, scope: &str, tenant: Option<&str>) -> Result<AccessToken, Failure> {
        let credential = self.credential(tenant)?;
        if let Some(address) = self.look_at
            && !matches!(timeout(LOOK, TcpStream::connect(address)).await, Ok(Ok(_)))
        {
            return Err(Failure::missing(self.name, "this is no machine in Azure"));
        }
        let scopes = [scope];
        let request = credential.get_token(&scopes, None);
        let answer = match self.limit {
            None => request.await,
            Some(limit) => timeout(limit, request).await.map_err(|_| {
                let text = format!("no answer after {} seconds", limit.as_secs());
                Failure::missing(self.name, text)
            })?,
        };
        let token =
            answer.map_err(|error| Failure::of(self.name, &error, self.is_missing_on_error))?;
        if token.token.secret().is_empty() {
            return Err(Failure::broken(self.name, "the token is empty"));
        }
        Ok(AccessToken {
            token: token.token.secret().to_owned(),
            expires_on: SystemTime::from(token.expires_on),
            refresh_on: None,
        })
    }
}

impl TokenSource for Source {
    fn fetch<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(async move { Ok(self.get(scope, None).await?) })
    }

    fn fetch_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(async move { Ok(self.get(scope, Some(tenant)).await?) })
    }
}
