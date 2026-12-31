//! The complete sign-in at the authorization server of an MCP server (OAuth 2.1), as [`Credentials`].
//!
//! Many MCP servers have a sign-in of their own. A [`SignIn`] finds the authorization server, registers the program when it must, shows the
//! person the page of the sign-in through the [`Browser`] of the program, and keeps the tokens in its [`TokenStore`]. It gets new tokens
//! without the person as long as the server allows it. The first call without a sign-in opens the page.
//!
//! ```no_run
//! # fn example() -> agent_framework_core::types::Result<()> {
//! use std::sync::Arc;
//!
//! use agent_framework_mcp::McpServer;
//! use agent_framework_mcp::oauth::{Client, Page, Returned, SignIn};
//!
//! let url = "https://mcp.example.com/mcp";
//! let client = Client::named("My program", "http://127.0.0.1:8765/callback");
//! // Show `page.issuer`, open `page.address`, and wait for the request to the callback.
//! let browser = |page: Page| async move {
//! #   let _ = page;
//!     Ok(Returned::Address("/callback?code=...&state=...".to_owned()))
//! };
//! let sign_in = SignIn::builder(url, client, browser).build()?;
//! let server = McpServer::http("docs", url).credentials(Arc::new(sign_in)).build()?;
//! # Ok(())
//! # }
//! ```
//!
//! **Trust.** The MCP server names its authorization server, so it decides where the person types a password. The program must show the person
//! the host of the page. A program on a server should allow only the authorization servers that it knows
//! ([`SignInBuilder::issuers`]). All addresses need `https`. A server in the internet cannot name an address with a private number, but a name
//! of a host can lead to one.

mod authority;
mod builder;
mod client;
mod page;
mod problem;
mod refresh;
mod resource;
mod store;
mod tokens;
mod web;

pub use builder::SignInBuilder;
pub use client::Client;
pub use page::{Browser, Page, Returned};
pub use problem::SignInProblem;
pub use store::{MemoryStore, TokenStore};

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Values};
use http::{HeaderMap, header};
use reqwest::Url;
use tokio::sync::OwnedMutexGuard;

use self::authority::{Authority, is_same_issuer};
use self::client::{Kind, Known};
use self::page::Secrets;
use self::problem::Stop;
use self::tokens::{Tokens, now};
use self::web::Web;
use crate::{CallHeaders, Credentials, Refusal, RefusalKind};

/// A token that a server refuses in its first minute does not get better with a refresh: the person signs in again.
const YOUNG: u64 = 60;

/// Says who the person of a run is.
type Who = Arc<dyn Fn(&Values) -> Option<String> + Send + Sync>;

/// Signs persons in at one MCP server and gives their tokens to it.
pub struct SignIn {
    web: Arc<Web>,
    client: Client,
    browser: Arc<dyn Browser>,
    store: Arc<dyn TokenStore>,
    who: Option<Who>,
    issuers: Option<Vec<String>>,
    scopes: Vec<String>,
    /// One sign-in or refresh of a person at a time, by the key of the person.
    turns: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("server", &self.host())
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

/// The person of a run.
struct Person {
    id: Option<String>,
    key: String,
}

impl Credentials for SignIn {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(async move {
            let headers = self.current(values).await;
            headers.map_err(|stop| stop.into_error(self.host()))
        })
    }

    fn headers_after<'a>(
        &'a self,
        values: &'a Values,
        refusal: &'a Refusal,
    ) -> BoxFuture<'a, Result<Option<CallHeaders>>> {
        Box::pin(async move {
            let headers = self.renewed(values, refusal).await;
            headers.map_err(|stop| stop.into_error(self.host()))
        })
    }
}

impl SignIn {
    /// Starts the settings for the MCP server at this address. It is the one of [`McpServer::http`](crate::McpServer::http).
    pub fn builder(
        server: impl Into<String>,
        client: Client,
        browser: impl Browser + 'static,
    ) -> SignInBuilder {
        SignInBuilder::new(server.into(), client, Arc::new(browser))
    }

    /// Forgets the tokens of the person of these values. The next call opens the page of the sign-in.
    ///
    /// The authorization server does not hear it. It can still have a session of the person in the browser.
    ///
    /// # Errors
    ///
    /// The values name no person, or the store failed.
    pub async fn sign_out(&self, values: &Values) -> Result<()> {
        let person = self.person(values);
        let person = person.map_err(|stop| stop.into_error(self.host()))?;
        let turn = self.turn(&person);
        let _turn = turn.lock().await;
        self.store.remove(&person.key).await
    }

    fn host(&self) -> &str {
        self.web.server.host_str().unwrap_or_default()
    }

    fn person(&self, values: &Values) -> Result<Person, Stop> {
        let id = match &self.who {
            None => None,
            Some(who) => Some(who(values).ok_or(SignInProblem::NoPerson)?),
        };
        let server = self.web.server.as_str();
        let key = match &id {
            None => store::key("owner", &[server]),
            Some(id) => store::key("person", &[server, id]),
        };
        Ok(Person { id, key })
    }

    /// The lock of this person.
    fn turn(&self, person: &Person) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turn) = turns.get(&person.key).and_then(Weak::upgrade) {
            return turn;
        }
        turns.retain(|_, turn| turn.strong_count() > 0);
        let turn = Arc::default();
        turns.insert(person.key.clone(), Arc::downgrade(&turn));
        turn
    }

    /// The tokens in the store. A text that nobody can read counts as no sign-in.
    async fn load(&self, person: &Person) -> Result<Option<Tokens>, Stop> {
        let Some(text) = self.store.load(&person.key).await? else {
            return Ok(None);
        };
        let Ok(tokens) = serde_json::from_str::<Tokens>(&text) else {
            let (server, problem) = (self.host(), SignInProblem::WrongRecord);
            // Safe in a log: `problem` is one of the names of this crate, and `server` is only the host.
            tracing::warn!(server, ?problem, "a saved sign-in is not used");
            return Ok(None);
        };
        // The settings can be newer than the sign-in.
        Ok(self.is_trusted(&tokens.issuer).then_some(tokens))
    }

    fn is_trusted(&self, issuer: &str) -> bool {
        let is_own = match &self.client.kind {
            Kind::Registered { issuer: own, .. } => is_same_issuer(own, issuer),
            Kind::New { .. } => true,
        };
        let is_known = self
            .issuers
            .as_ref()
            .is_none_or(|known| known.iter().any(|known| is_same_issuer(known, issuer)));
        is_own && is_known
    }

    /// The headers for a new call. Without a sign-in the call goes out without a token, and the server says what it wants.
    async fn current(&self, values: &Values) -> Result<CallHeaders, Stop> {
        let person = self.person(values)?;
        let tokens = self.load(&person).await?;
        if tokens.as_ref().is_none_or(Tokens::is_valid) {
            // Without the lock: a call with a good token does not wait for a person who signs in for another call.
            return headers_of(&person, tokens.as_ref());
        }
        let mut turn = self.turn(&person).lock_owned().await;
        let mut tokens = self.load(&person).await?;
        if let Some(old) = tokens.take_if(|tokens| !tokens.is_valid()) {
            (tokens, turn) = self.refresh(&person, old, turn).await?;
        }
        drop(turn);
        headers_of(&person, tokens.as_ref())
    }

    /// Gets a new token without the person. The work ends also when nobody waits for it: a server takes a refresh token only once, so the new
    /// one must reach the store.
    async fn refresh(
        &self,
        person: &Person,
        old: Tokens,
        turn: OwnedMutexGuard<()>,
    ) -> Result<(Option<Tokens>, OwnedMutexGuard<()>), Stop> {
        let (web, store) = (Arc::clone(&self.web), Arc::clone(&self.store));
        let key = person.key.clone();
        let work = tokio::spawn(async move {
            let next = refresh::run(&web, &*store, &key, &old).await;
            (next, turn)
        });
        let (next, turn) = work.await.map_err(|_| SignInProblem::NotReachable)?;
        let next = next?.filter(|next| next.is_valid() && self.is_trusted(&next.issuer));
        Ok((next, turn))
    }

    /// Headers in place of the refused ones.
    async fn renewed(
        &self,
        values: &Values,
        refusal: &Refusal,
    ) -> Result<Option<CallHeaders>, Stop> {
        let person = self.person(values)?;
        let mut turn = self.turn(&person).lock_owned().await;
        let held = self.load(&person).await?;
        let sent = refusal.sent.get(header::AUTHORIZATION);
        let is_newer = |tokens: &Tokens| tokens::header(&tokens.grant.token).as_ref() != sent;
        let has_asked = |tokens: &Tokens| {
            let has = |scope| tokens.asked.contains(scope);
            refusal.scopes.iter().all(has)
        };
        let next = match refusal.kind {
            RefusalKind::SignInNeeded => {
                // Another call or another process was faster.
                if let Some(tokens) = &held
                    && is_newer(tokens)
                    && tokens.is_valid()
                {
                    return headers_of(&person, held.as_ref()).map(Some);
                }
                let old = held.as_ref();
                let old = old.filter(|old| now().saturating_sub(old.grant.got_at) >= YOUNG);
                match old {
                    Some(old) => {
                        let next;
                        (next, turn) = self.refresh(&person, old.clone(), turn).await?;
                        next
                    }
                    None => None,
                }
            }
            RefusalKind::MoreRightsNeeded => {
                if held.as_ref().is_some_and(has_asked) {
                    // The program asked for these rights already. When the server gave fewer, a new question gives no more.
                    let newer = held.as_ref().filter(|tokens| is_newer(tokens));
                    let headers = newer.map(|tokens| headers_of(&person, Some(tokens)));
                    return headers.transpose();
                }
                None
            }
        };
        let next = match next {
            Some(next) => Some(next),
            None => self.ask(&person, values, refusal, held.as_ref()).await?,
        };
        drop(turn);
        let headers = next.map(|tokens| headers_of(&person, Some(&tokens)));
        headers.transpose()
    }

    /// The person signs in. `None`: the person said no.
    async fn ask(
        &self,
        person: &Person,
        values: &Values,
        refusal: &Refusal,
        held: Option<&Tokens>,
    ) -> Result<Option<Tokens>, Stop> {
        let place = refusal.resource_metadata.as_deref();
        let resource = resource::find(&self.web, place, |issuer| self.is_trusted(issuer)).await?;
        let authority = authority::find(&self.web, &resource.issuer).await?;
        // The rights of now, so that a new right does not take an old one away.
        let held = held.filter(|held| is_same_issuer(&held.issuer, &authority.issuer));
        let mut scopes = held.map_or_else(Vec::new, |held| held.grant.scopes.clone());
        // The refusal says what this request needs. The metadata only say what is usual.
        let is_named = !refusal.scopes.is_empty();
        add(
            &mut scopes,
            if is_named {
                &refusal.scopes
            } else {
                &resource.scopes
            },
        );
        add(&mut scopes, &self.scopes);
        if authority.knows_offline && !scopes.is_empty() {
            add(&mut scopes, &["offline_access".to_owned()]);
        }

        let (known, saved) = self.known(&authority).await?;
        let secrets = Secrets::new();
        let redirect = self.client.redirect.as_str();
        let page = Page {
            server: resource::name_of(&self.web.server),
            person: person.id.clone(),
            values: values.clone(),
            issuer: authority.issuer.clone(),
            scopes: scopes.clone(),
            address: secrets.address(&authority, known.id(), redirect, &resource.name, &scopes),
            redirect: redirect.to_owned(),
            state: secrets.state.clone(),
        };
        let code = match self.browser.open(&page).await? {
            Returned::Address(address) => secrets.code(&authority, redirect, &address),
            Returned::Cancelled => Ok(None),
        };
        let grant = match code {
            Ok(Some(code)) => {
                let fields = [
                    ("grant_type", "authorization_code"),
                    ("code", &code),
                    ("redirect_uri", redirect),
                    ("code_verifier", &secrets.verifier),
                    ("resource", &resource.name),
                ];
                let token = authority.token.clone();
                let grant = tokens::ask(&self.web, token, &known, &fields, &scopes).await;
                grant.map(Some)
            }
            Ok(None) => Ok(None),
            Err(problem) => Err(problem.into()),
        };
        let is_lost = matches!(
            grant,
            Ok(None) | Err(Stop::Problem(SignInProblem::UnknownClient))
        );
        if let Some(key) = saved.filter(|_| is_lost) {
            // A server that forgot the program shows only an error page, and the person closes it. The next sign-in registers again.
            self.store.remove(&key).await?;
        }
        let Some(grant) = grant? else {
            return Ok(None);
        };
        let tokens = Tokens {
            issuer: authority.issuer,
            place: authority.token.into(),
            resource: resource.name,
            client: known,
            asked: scopes,
            grant,
        };
        tokens.save(&*self.store, &person.key).await?;
        Ok(Some(tokens))
    }

    /// The program at this server, and the key of a registration that was in the store.
    async fn known(&self, authority: &Authority) -> Result<(Known, Option<String>), Stop> {
        let (name, description, can_register) = match &self.client.kind {
            Kind::Registered { id, secret, .. } => {
                return Ok((Known::new(id, secret.as_deref(), authority), None));
            }
            Kind::New {
                name,
                description,
                can_register,
            } => (name, description, *can_register),
        };
        if let Some(description) = description
            && authority.reads_client_addresses
        {
            return Ok((Known::new(description, None, authority), None));
        }
        let place: Option<Url> = authority.registration.clone().filter(|_| can_register);
        let place = place.ok_or(SignInProblem::NoRegistration)?;
        let redirect = self.client.redirect.as_str();
        let key = store::key("client", &[&authority.issuer, name, redirect]);
        let saved = self.store.load(&key).await?;
        let saved = saved.and_then(|text| serde_json::from_str::<Known>(&text).ok());
        if let Some(known) = saved.filter(|known| known.is_valid(now())) {
            return Ok((known, Some(key)));
        }
        let known = client::register(&self.web, place, name, redirect).await?;
        let text = serde_json::to_string(&known).map_err(|_| SignInProblem::WrongRecord)?;
        self.store.save(&key, &text).await?;
        Ok((known, None))
    }
}

fn headers_of(person: &Person, tokens: Option<&Tokens>) -> Result<CallHeaders, Stop> {
    let mut headers = HeaderMap::new();
    if let Some(tokens) = tokens {
        let value = tokens::header(&tokens.grant.token).ok_or(SignInProblem::WrongRecord)?;
        headers.insert(header::AUTHORIZATION, value);
    }
    let call = CallHeaders::new(headers);
    Ok(match &person.id {
        Some(id) => call.of(id),
        // It is the only person, and the connection stays the same with a new token.
        None => call.within("owner"),
    })
}

/// Adds the rights that are not there yet.
fn add(scopes: &mut Vec<String>, more: &[String]) {
    for scope in more {
        if !scopes.contains(scope) {
            scopes.push(scope.clone());
        }
    }
}
