//! How an authorization server knows this program.

use std::fmt;

use agent_framework_core::types::{JsonMap, Result as FrameworkResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::{HeaderValue, StatusCode, header};
use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::authority::Authority;
use super::problem::{SignInProblem, Stop};
use super::web::{Web, form, is_redirect_safe, is_this_computer, text};
use crate::error::wrong_setting;

/// This program, as an authorization server knows it.
#[derive(Clone)]
pub struct Client {
    pub(super) kind: Kind,
    /// Where the browser goes after the sign-in.
    pub(super) redirect: String,
}

#[derive(Clone)]
pub(super) enum Kind {
    /// Somebody registered the program at this server.
    Registered {
        issuer: String,
        id: String,
        secret: Option<String>,
    },
    /// The program presents itself.
    New {
        name: String,
        /// The address with the description of the program, which is also its id.
        description: Option<String>,
        can_register: bool,
    },
}

impl Client {
    /// A program that presents itself with a name. `redirect` is the address where the browser goes after the sign-in: it has `https`, or `http`
    /// with `127.0.0.1`, `[::1]` or `localhost`.
    ///
    /// It registers itself at each new authorization server that allows it. [`described_at`](Self::described_at) is the newer way.
    #[must_use]
    pub fn named(name: impl Into<String>, redirect: impl Into<String>) -> Self {
        Self {
            kind: Kind::New {
                name: name.into(),
                description: None,
                can_register: true,
            },
            redirect: redirect.into(),
        }
    }

    /// A program that somebody registered at the authorization server `issuer`. Its id goes to no other server.
    #[must_use]
    pub fn registered(
        issuer: impl Into<String>,
        id: impl Into<String>,
        redirect: impl Into<String>,
    ) -> Self {
        Self {
            kind: Kind::Registered {
                issuer: issuer.into(),
                id: id.into(),
                secret: None,
            },
            redirect: redirect.into(),
        }
    }

    /// The secret of a registered program. Without one the program is public, as each program on the computer of a person is.
    #[must_use]
    pub fn secret(mut self, value: impl Into<String>) -> Self {
        if let Kind::Registered { secret, .. } = &mut self.kind {
            *secret = Some(value.into());
        }
        self
    }

    /// The `https` address of a JSON document that describes the program (Client ID Metadata Document). You publish it, with this address as its
    /// `client_id`. It is used at each server that knows this way, in place of a registration.
    #[must_use]
    pub fn described_at(mut self, address: impl Into<String>) -> Self {
        if let Kind::New { description, .. } = &mut self.kind {
            *description = Some(address.into());
        }
        self
    }

    /// Does not register at a server that knows no other way.
    #[must_use]
    pub const fn without_registration(mut self) -> Self {
        if let Kind::New { can_register, .. } = &mut self.kind {
            *can_register = false;
        }
        self
    }

    pub(super) fn check(&self) -> FrameworkResult<()> {
        let redirect = Url::parse(&self.redirect).ok();
        if !redirect.is_some_and(|redirect| is_redirect_safe(&redirect)) {
            return Err(wrong_setting(
                "The redirect address of a sign-in must have https, or http and this computer.",
            ));
        }
        if let Kind::New {
            description: Some(description),
            ..
        } = &self.kind
        {
            let address = Url::parse(description).ok();
            let is_good = |address: &Url| address.scheme() == "https" && address.path() != "/";
            if !address.is_some_and(|address| is_good(&address)) {
                return Err(wrong_setting(
                    "The address that describes the program must have https and a path.",
                ));
            }
        }
        Ok(())
    }
}

/// Without the secret.
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Client");
        match &self.kind {
            Kind::Registered { issuer, id, .. } => debug.field("issuer", issuer).field("id", id),
            Kind::New { name, .. } => debug.field("name", name),
        };
        debug.finish_non_exhaustive()
    }
}

/// The program at one authorization server. It has no `Debug`: it can have a secret.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Known {
    id: String,
    proof: Proof,
    /// When the secret ends, in seconds since 1970.
    ends_at: Option<u64>,
}

/// How the program shows that it is itself.
#[derive(Clone, Serialize, Deserialize)]
enum Proof {
    /// A public program shows only the proof of the code (PKCE).
    None,
    /// A secret in the header `Authorization`.
    Basic(String),
    /// A secret among the fields.
    Post(String),
}

impl Known {
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn is_valid(&self, now: u64) -> bool {
        self.ends_at.is_none_or(|end| now < end)
    }

    /// A public program, or a registered one with its secret.
    pub(super) fn new(id: &str, secret: Option<&str>, authority: &Authority) -> Self {
        let proofs = authority.proofs.as_deref();
        let takes =
            |proof: &str| proofs.is_some_and(|proofs| proofs.iter().any(|known| known == proof));
        let proof = match secret {
            None => Proof::None,
            Some(secret) if takes("client_secret_post") && !takes("client_secret_basic") => {
                Proof::Post(secret.to_owned())
            }
            Some(secret) => Proof::Basic(secret.to_owned()),
        };
        Self {
            id: id.to_owned(),
            proof,
            ends_at: None,
        }
    }

    /// A request for a token with the proof of the program.
    pub(super) fn ask(&self, web: &Web, address: Url, fields: &[(&str, &str)]) -> RequestBuilder {
        let mut fields = fields.to_vec();
        let mut request = web
            .client
            .post(address)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        match &self.proof {
            Proof::None => fields.push(("client_id", &self.id)),
            Proof::Post(secret) => {
                fields.extend([("client_id", self.id.as_str()), ("client_secret", secret)]);
            }
            Proof::Basic(secret) => {
                // Both parts are written as in a form before they are joined (RFC 6749, 2.3.1).
                let part = |text| form([("", text)]).trim_start_matches('=').to_owned();
                let both = format!("{}:{}", part(&self.id), part(secret));
                let value = format!("Basic {}", STANDARD.encode(both));
                if let Ok(mut value) = HeaderValue::try_from(value) {
                    value.set_sensitive(true);
                    request = request.header(header::AUTHORIZATION, value);
                }
            }
        }
        request.body(form(fields))
    }
}

/// Registers the program (RFC 7591).
pub(super) async fn register(
    web: &Web,
    place: Url,
    name: &str,
    redirect: &str,
) -> Result<Known, Stop> {
    // OpenID servers take an address on this computer only from a native program.
    let is_native = Url::parse(redirect).is_ok_and(|redirect| is_this_computer(&redirect));
    let program = json!({
        "client_name": name,
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "application_type": if is_native { "native" } else { "web" },
    });
    let request = web.client.post(place);
    let request = request.header(header::CONTENT_TYPE, "application/json");
    let (status, body) = web.send(request.body(program.to_string())).await?;
    let is_done = matches!(status, StatusCode::OK | StatusCode::CREATED);
    let known = body.filter(|_| is_done).and_then(|body| read(&body));
    known.ok_or(SignInProblem::RegistrationRefused.into())
}

/// The server can give another kind of proof than the program asked for. `None`: the program cannot use it.
fn read(body: &JsonMap) -> Option<Known> {
    let id = text(body, "client_id").filter(|id| !id.is_empty())?;
    let secret = text(body, "client_secret").map(str::to_owned);
    let proof = match text(body, "token_endpoint_auth_method") {
        Some("none") => Proof::None,
        Some("client_secret_basic") => Proof::Basic(secret?),
        Some("client_secret_post") => Proof::Post(secret?),
        Some(_) => return None,
        // The standard says `Basic` for a server that does not name it. Without a secret there is nothing to show.
        None => secret.map_or(Proof::None, Proof::Basic),
    };
    // 0 is a secret without an end.
    let ends_at = body.get("client_secret_expires_at").and_then(Value::as_u64);
    Some(Known {
        id: id.to_owned(),
        ends_at: ends_at.filter(|end| *end > 0 && !matches!(proof, Proof::None)),
        proof,
    })
}
