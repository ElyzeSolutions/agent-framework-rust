//! Tests of rules that no test of Python and .NET has: many servers, many persons, limits and secrets.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    reason = "a test reads better with a JSON value in place, and with `is_empty`"
)]

#[path = "../dotnet/kit.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod kit;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod support;

mod agent;
mod cache;
mod definitions;
mod elicitation;
mod failures;
mod flood;
mod limits;
#[cfg(feature = "oauth")]
mod oauth;
mod persons;
mod policy;
mod process;
mod progress;
mod protocol;
mod reload;
mod replaced;
mod resources;
mod sampling;
mod secrets;
mod sign_in;
mod skills;
mod slow;
mod spans;
mod stops;
mod toolset;
mod trust;

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{CallHeaders, Credentials};
use http::{HeaderMap, HeaderValue};

/// The token of the person who asks.
#[derive(Clone)]
struct Token(&'static str);

/// Takes the token out of the values. The id of a person is the part of the token before `-`.
struct SignIn;

impl Credentials for SignIn {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(async move {
            let Token(token) = values.get::<Token>().expect("a run without a person");
            let value = HeaderValue::from_str(&format!("Bearer {token}")).unwrap();
            let headers = HeaderMap::from_iter([(http::header::AUTHORIZATION, value)]);
            let (person, _) = token.split_once('-').unwrap();
            Ok(CallHeaders::new(headers).of(person))
        })
    }
}

fn sign_in() -> Arc<dyn Credentials> {
    Arc::new(SignIn)
}

/// The values of a run of this person.
fn run_of(token: &'static str) -> Values {
    Values::new().with(Token(token))
}

/// The token of a request.
fn token(headers: &HeaderMap) -> &str {
    let value = headers.get(http::header::AUTHORIZATION).unwrap();
    value.to_str().unwrap().strip_prefix("Bearer ").unwrap()
}

/// Lets the other tasks run until they wait.
async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}
