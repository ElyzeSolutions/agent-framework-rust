//! The page of the authorization server where the person signs in.

use std::fmt;

use agent_framework_core::types::Result as FrameworkResult;
use agent_framework_core::{BoxFuture, Values};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::authority::Authority;
use super::problem::SignInProblem;

/// Shows a person the page of a sign-in and waits until the browser comes back.
pub trait Browser: Send + Sync {
    /// Opens the page and gives the address where the browser came back.
    ///
    /// Open it only in a browser that the person knows, and never in a window of the program that can read what the person types. The address
    /// is of another server. Before a server opens an address of another server for a person, the person should see its host.
    ///
    /// When nobody waits for the answer any more, the future is dropped.
    ///
    /// # Errors
    ///
    /// The page could not be shown. The call of the program ends with the refusal of the MCP server.
    fn open<'a>(&'a self, page: &'a Page) -> BoxFuture<'a, FrameworkResult<Returned>>;
}

impl<F, B> Browser for F
where
    F: Fn(Page) -> B + Send + Sync,
    B: Future<Output = FrameworkResult<Returned>> + Send + 'static,
{
    fn open<'a>(&'a self, page: &'a Page) -> BoxFuture<'a, FrameworkResult<Returned>> {
        Box::pin(self(page.clone()))
    }
}

/// A sign-in that waits for its person. `Debug` does not show the address.
#[derive(Clone)]
#[non_exhaustive]
pub struct Page {
    /// The address of the MCP server that needs the sign-in.
    pub server: String,
    /// The person who must sign in, when the program has several ones. Show the page to nobody else.
    pub person: Option<String>,
    /// The values of the run whose call needs the sign-in.
    pub values: Values,
    /// The authorization server. The person gives it a password, so the person should see its name.
    pub issuer: String,
    /// The rights that the program asks for.
    pub scopes: Vec<String>,
    /// The address to open.
    pub address: String,
    /// Where the browser comes back. It is the one of the [`Client`](super::Client).
    pub redirect: String,
    /// The value of `state` in the address where the browser comes back. A web program finds the waiting sign-in with it. It must also check that
    /// the request comes from the browser session of this person.
    pub state: String,
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page")
            .field("issuer", &self.issuer)
            .field("scopes", &self.scopes)
            .field("redirect", &self.redirect)
            .finish_non_exhaustive()
    }
}

/// The end of a page.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Returned {
    /// The address where the browser came back, with all after its `?`. The part from the path on is enough.
    Address(String),
    /// The person closed the page or said no.
    Cancelled,
}

/// Without the address: it has the code.
impl fmt::Debug for Returned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Address(_) => "Address(..)",
            Self::Cancelled => "Cancelled",
        })
    }
}

/// The secrets of one sign-in.
pub(super) struct Secrets {
    pub(super) state: String,
    /// It goes only to the place for the token, so a stolen code is worth nothing (PKCE).
    pub(super) verifier: String,
}

impl Secrets {
    pub(super) fn new() -> Self {
        // Each one has 244 random bits from a safe source.
        let random = || format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        Self {
            state: random(),
            verifier: random(),
        }
    }

    /// The address of the page.
    pub(super) fn address(
        &self,
        authority: &Authority,
        client: &str,
        redirect: &str,
        resource: &str,
        scopes: &[String],
    ) -> String {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&self.verifier));
        let mut address = authority.authorization.clone();
        {
            let mut fields = address.query_pairs_mut();
            fields.extend_pairs([
                ("response_type", "code"),
                ("client_id", client),
                ("redirect_uri", redirect),
                ("state", &self.state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("resource", resource),
            ]);
            if !scopes.is_empty() {
                fields.append_pair("scope", &scopes.join(" "));
            }
            if scopes.iter().any(|scope| scope == "offline_access") {
                // OpenID servers give a refresh token only after a yes of the person.
                fields.append_pair("prompt", "consent");
            }
        }
        address.into()
    }

    /// Reads the code out of the address where the browser came back. `None`: the person said no.
    pub(super) fn code(
        &self,
        authority: &Authority,
        redirect: &str,
        returned: &str,
    ) -> Result<Option<String>, SignInProblem> {
        const WRONG: SignInProblem = SignInProblem::WrongReturn;
        let address = Url::parse(redirect).and_then(|redirect| redirect.join(returned));
        let address = address.map_err(|_| WRONG)?;
        let one = |wanted: &str| {
            let mut found = address.query_pairs().filter(|(name, _)| name == wanted);
            let first = found.next().map(|(_, value)| value.into_owned());
            // A field that is there twice is an attack or a mistake.
            found.next().map_or(Ok(first), |_| Err(WRONG))
        };
        if one("state")?.as_deref() != Some(self.state.as_str()) {
            return Err(WRONG);
        }
        // Before anything else counts: the code of one server must not go to another one (RFC 9207).
        let is_named = match one("iss")? {
            Some(issuer) => issuer == authority.issuer,
            None => !authority.names_itself,
        };
        if !is_named {
            return Err(WRONG);
        }
        match one("error")?.as_deref() {
            None => {}
            Some("access_denied") => return Ok(None),
            Some("unauthorized_client" | "invalid_client") => {
                return Err(SignInProblem::UnknownClient);
            }
            Some(_) => return Err(SignInProblem::Refused),
        }
        let code = one("code")?.filter(|code| !code.is_empty());
        code.map(Some).ok_or(WRONG)
    }
}
