//! Signs a person in and gets a token.
//!
//! The Python version uses the library MSAL, which opens a browser and keeps tokens. There is no such library of Microsoft for Rust.
//! So the program brings the sign-in as a [`SignIn`], and this file keeps the order: first without the person, then with them.

use std::error::Error as StdError;

use agent_framework_core::Secret;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::BoxFuture;

/// The right that a token needs for the public cloud.
pub const DEFAULT_SCOPE: &str = "https://api.powerplatform.com/.default";

/// Why there is no token.
pub type SignInError = Box<dyn StdError + Send + Sync>;

/// The app for which a person signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignInApp<'a> {
    /// The id of the app registration.
    pub client_id: &'a str,
    /// The address of the service that signs people in, with the tenant.
    pub authority: &'a str,
    /// What the token must allow.
    pub scopes: &'a [String],
}

/// A person who signed in before.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Account {
    /// The id of the account in the store of the sign-in.
    pub id: String,
    /// The name with which the person signs in.
    pub username: Option<String>,
}

impl Account {
    /// An account with this id.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            username: None,
        }
    }
}

/// How people sign in. It keeps the tokens until they are old: the agent asks before each request.
pub trait SignIn: Send + Sync {
    /// The people who signed in before, only those with this name when there is one.
    fn accounts<'a>(
        &'a self,
        app: SignInApp<'a>,
        username: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Account>, SignInError>>;

    /// A token without a question to the person. `None` when this is not possible.
    fn silent<'a>(
        &'a self,
        app: SignInApp<'a>,
        account: &'a Account,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>>;

    /// Asks the person. `None` when they did not sign in.
    fn interactive<'a>(
        &'a self,
        app: SignInApp<'a>,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>>;
}

/// For whom and for what a token is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenRequest {
    /// The id of the app registration.
    pub client_id: String,
    /// The tenant of the app registration.
    pub tenant_id: String,
    /// The person, when several signed in before.
    pub username: Option<String>,
    /// What the token must allow. Without one it is [`DEFAULT_SCOPE`].
    pub scopes: Vec<String>,
}

/// Gets a token: from an earlier sign-in when there is one, or else from the person.
///
/// # Errors
///
/// The id of the app or of the tenant is missing, or the person did not sign in.
pub async fn acquire_token(sign_in: &dyn SignIn, request: &TokenRequest) -> Result<Secret> {
    let missing = |name: &str| {
        let text = format!("{name} ID is required for token acquisition.");
        Error::new(ErrorKind::InvalidValue, text)
    };
    if request.client_id.is_empty() {
        return Err(missing("Client"));
    }
    if request.tenant_id.is_empty() {
        return Err(missing("Tenant"));
    }
    let authority = format!("https://login.microsoftonline.com/{}", request.tenant_id);
    let default = [DEFAULT_SCOPE.to_owned()];
    let app = SignInApp {
        client_id: &request.client_id,
        authority: &authority,
        scopes: if request.scopes.is_empty() {
            &default
        } else {
            &request.scopes
        },
    };
    let accounts = sign_in.accounts(app, request.username.as_deref()).await;
    let accounts = accounts.map_err(failed)?;
    if let Some(account) = accounts.first() {
        match sign_in.silent(app, account).await {
            Ok(Some(token)) if !token.is_empty() => return Ok(token),
            Ok(_) => tracing::debug!("There is no saved token. The person must sign in."),
            Err(error) => {
                let error = Error::other(error);
                tracing::warn!(error = %log_text(&error), "The saved sign-in gave no token.");
            }
        }
    }
    let token = sign_in.interactive(app).await;
    let token = token.map_err(failed)?;
    token.filter(|token| !token.is_empty()).ok_or_else(|| {
        let text = "Authentication token cannot be acquired.";
        Error::new(ErrorKind::AgentInvalidAuth, text)
    })
}

fn failed(error: SignInError) -> Error {
    let text = format!("Failed to acquire authentication token: {error}");
    Error::new(ErrorKind::AgentInvalidAuth, text).with_source(error)
}
