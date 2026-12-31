//! The tokens of a person and the requests for them.

use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::types::JsonMap;
use http::{HeaderValue, StatusCode};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::client::Known;
use super::problem::{SignInProblem, Stop};
use super::store::TokenStore;
use super::web::{Web, text};

/// The sign-in of one person at one server, as the store keeps it. It has no `Debug`: it is a secret.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Tokens {
    pub(super) issuer: String,
    /// The place for the next token. It was checked when the person signed in.
    pub(super) place: String,
    pub(super) resource: String,
    pub(super) client: Known,
    /// The rights that the program asked for. The server can give fewer.
    pub(super) asked: Vec<String>,
    #[serde(flatten)]
    pub(super) grant: Grant,
}

/// What an authorization server gives. Times are in seconds since 1970.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Grant {
    pub(super) token: String,
    pub(super) refresh: Option<String>,
    pub(super) scopes: Vec<String>,
    pub(super) got_at: u64,
    /// `None`: the server did not say it.
    pub(super) ends_at: Option<u64>,
}

impl Tokens {
    pub(super) fn is_valid(&self) -> bool {
        self.grant.ends_at.is_none_or(|end| now() < end)
    }

    pub(super) async fn save(&self, store: &dyn TokenStore, key: &str) -> Result<(), Stop> {
        let text = serde_json::to_string(self).map_err(|_| SignInProblem::WrongRecord)?;
        Ok(store.save(key, &text).await?)
    }
}

/// Asks for a token. `scopes` are the rights when the answer does not name them.
pub(super) async fn ask(
    web: &Web,
    place: Url,
    client: &Known,
    fields: &[(&str, &str)],
    scopes: &[String],
) -> Result<Grant, Stop> {
    let (status, body) = web.send(client.ask(web, place, fields)).await?;
    let body = body.unwrap_or_default();
    if status != StatusCode::OK {
        let problem = match text(&body, "error") {
            Some("invalid_client" | "unauthorized_client") => SignInProblem::UnknownClient,
            _ => SignInProblem::NoToken,
        };
        return Err(problem.into());
    }
    read(&body, scopes).ok_or(SignInProblem::WrongToken.into())
}

fn read(body: &JsonMap, scopes: &[String]) -> Option<Grant> {
    let token = text(body, "access_token").filter(|token| !token.is_empty())?;
    if !text(body, "token_type")?.eq_ignore_ascii_case("bearer") {
        return None;
    }
    header(token)?;
    let got_at = now();
    // Some servers write the number as a text.
    let seconds = body.get("expires_in").and_then(|value| match value {
        Value::String(text) => text.parse().ok(),
        value => value.as_u64(),
    });
    let ends_at = seconds.map(|seconds: u64| {
        // A little earlier, so that a token does not end on its way.
        got_at.saturating_add(seconds - (seconds / 10).min(30))
    });
    let given = text(body, "scope").map(|given| given.split_whitespace().map(str::to_owned));
    let refresh = text(body, "refresh_token").filter(|token| !token.is_empty());
    Some(Grant {
        token: token.to_owned(),
        refresh: refresh.map(str::to_owned),
        scopes: given.map_or_else(|| scopes.to_vec(), Iterator::collect),
        got_at,
        ends_at,
    })
}

/// `None`: this text cannot be in a header.
pub(super) fn header(token: &str) -> Option<HeaderValue> {
    let mut value = HeaderValue::try_from(format!("Bearer {token}")).ok()?;
    value.set_sensitive(true);
    Some(value)
}

/// The seconds since 1970.
pub(super) fn now() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default().as_secs()
}
