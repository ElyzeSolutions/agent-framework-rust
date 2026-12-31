//! A new token without the person.

use reqwest::Url;

use super::problem::{SignInProblem, Stop};
use super::store::TokenStore;
use super::tokens::{Grant, Tokens, ask};
use super::web::Web;

/// Gets a new token and keeps it. `None`: the sign-in ended, and the person must sign in again.
pub(super) async fn run(
    web: &Web,
    store: &dyn TokenStore,
    key: &str,
    old: &Tokens,
) -> Result<Option<Tokens>, Stop> {
    let Some(refresh) = &old.grant.refresh else {
        return Ok(None);
    };
    let place = Url::parse(&old.place).map_err(|_| SignInProblem::WrongRecord)?;
    let fields = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("resource", &old.resource),
    ];
    match ask(web, place, &old.client, &fields, &old.grant.scopes).await {
        Ok(grant) => {
            let mut next = old.clone();
            next.grant = Grant {
                // A server that gives no new one still takes the old one.
                refresh: grant.refresh.or_else(|| old.grant.refresh.clone()),
                ..grant
            };
            next.save(store, key).await?;
            Ok(Some(next))
        }
        Err(Stop::Problem(
            SignInProblem::NoToken | SignInProblem::UnknownClient | SignInProblem::WrongToken,
        )) => {
            // Another process can have used the refresh token first.
            let newer = store.load(key).await?;
            let newer = newer.and_then(|text| serde_json::from_str::<Tokens>(&text).ok());
            let newer = newer.filter(|newer| newer.grant.token != old.grant.token);
            if newer.is_none() {
                let mut ended = old.clone();
                ended.grant.refresh = None;
                ended.save(store, key).await?;
            }
            Ok(newer)
        }
        Err(stop) => Err(stop),
    }
}
