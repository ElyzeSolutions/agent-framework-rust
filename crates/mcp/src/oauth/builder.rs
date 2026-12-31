//! The settings of a sign-in.

use std::fmt;
use std::sync::{Arc, Mutex};

use agent_framework_core::Values;
use agent_framework_core::types::Result;

use super::web::Web;
use super::{Browser, Client, MemoryStore, SignIn, TokenStore, Who};
use crate::sdk::ConfigureHttp;

/// The settings of a [`SignIn`].
#[must_use]
pub struct SignInBuilder {
    server: String,
    client: Client,
    browser: Arc<dyn Browser>,
    store: Arc<dyn TokenStore>,
    who: Option<Who>,
    issuers: Option<Vec<String>>,
    scopes: Vec<String>,
    configure: Option<ConfigureHttp>,
}

impl SignInBuilder {
    pub(super) fn new(server: String, client: Client, browser: Arc<dyn Browser>) -> Self {
        Self {
            server,
            client,
            browser,
            store: Arc::new(MemoryStore::new()),
            who: None,
            issuers: None,
            scopes: Vec::new(),
            configure: None,
        }
    }

    /// Says who the person of a run is, with an id that stays the same. Each person has an own sign-in. `None` ends the call.
    ///
    /// Without this function all runs are of one person, as in a program on the computer of a person. A program with several persons must set it.
    pub fn person(
        mut self,
        who: impl Fn(&Values) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.who = Some(Arc::new(who));
        self
    }

    /// Where the tokens are. The default is the memory of the process.
    pub fn store(mut self, store: Arc<dyn TokenStore>) -> Self {
        self.store = store;
        self
    }

    /// The authorization servers that the program trusts, by their names. Without it, each one that the MCP server names is good. A client that is
    /// [registered](Client::registered) trusts only its own one.
    pub fn issuers(mut self, issuers: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.issuers = Some(issuers.into_iter().map(Into::into).collect());
        self
    }

    /// Rights to ask for in each sign-in, together with the ones that the server names.
    pub fn scopes(mut self, scopes: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.scopes = scopes.into_iter().map(Into::into).collect();
        self
    }

    /// Changes the HTTP client of the sign-in, for example its proxy. It never follows a redirect.
    pub fn configure_http(
        mut self,
        configure: impl Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder + Send + Sync + 'static,
    ) -> Self {
        self.configure = Some(Arc::new(configure));
        self
    }

    /// Checks the settings. No request goes out.
    ///
    /// # Errors
    ///
    /// An address is not valid or not safe.
    pub fn build(self) -> Result<SignIn> {
        self.client.check()?;
        Ok(SignIn {
            web: Arc::new(Web::new(&self.server, self.configure.as_ref())?),
            client: self.client,
            browser: self.browser,
            store: self.store,
            who: self.who,
            issuers: self.issuers,
            scopes: self.scopes,
            turns: Mutex::default(),
        })
    }
}

impl fmt::Debug for SignInBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInBuilder")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}
