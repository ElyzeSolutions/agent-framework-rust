//! The keys, and where they come from.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{BoxFuture, CredentialError};

use crate::Profile;

const ACCESS_KEY: &str = "AWS_ACCESS_KEY_ID";
const SECRET_KEY: &str = "AWS_SECRET_ACCESS_KEY";
const SESSION_TOKEN: &str = "AWS_SESSION_TOKEN";

/// The keys of one identity.
#[derive(Clone)]
#[non_exhaustive]
pub struct Credentials {
    /// The public part. It goes out with each request.
    pub access_key_id: String,
    /// The secret part. It never leaves the program.
    pub secret_access_key: Secret,
    /// Belongs to keys that end after some time.
    pub session_token: Option<Secret>,
}

impl Credentials {
    /// Keys without an end.
    pub fn new(access_key_id: impl Into<String>, secret_access_key: impl Into<Secret>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            session_token: None,
        }
    }

    /// Adds the token of a session. An empty one counts as none.
    #[must_use]
    pub fn with_session_token(mut self, token: impl Into<Secret>) -> Self {
        self.session_token = Some(token.into()).filter(|token| !token.is_empty());
        self
    }
}

/// The id of a key also says whose it is, so nothing is shown.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials(***)")
    }
}

/// Gives the keys for each request.
///
/// Write your own for a profile, a role or the identity of a machine. Keep keys until they are old, so that this is fast.
pub trait CredentialSource: Send + Sync {
    /// Returns keys that are valid now.
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>>;
}

/// Fixed keys.
impl CredentialSource for Credentials {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin(async { Ok(self.clone()) })
    }
}

#[deny(clippy::missing_trait_methods)]
impl<T: CredentialSource + ?Sized> CredentialSource for Arc<T> {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        (**self).credentials()
    }
}

struct FromFn<F>(F);

impl<F, B> CredentialSource for FromFn<F>
where
    F: Fn() -> B + Send + Sync,
    B: Future<Output = Result<Credentials, CredentialError>> + Send + 'static,
{
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin((self.0)())
    }
}

/// The keys of an async function.
pub fn credentials_from<F, B>(give: F) -> impl CredentialSource
where
    F: Fn() -> B + Send + Sync,
    B: Future<Output = Result<Credentials, CredentialError>> + Send + 'static,
{
    FromFn(give)
}

/// The keys in `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN`.
///
/// It reads them for each request, so a program can change them.
#[derive(Debug, Clone, Default)]
pub struct EnvironmentCredentials(Settings);

impl EnvironmentCredentials {
    /// Reads from these settings: their file first, then their environment. Their prefix does not count.
    #[must_use]
    pub fn new(settings: &Settings) -> Self {
        Self(settings.with_prefix(""))
    }

    fn find(&self) -> Result<Credentials, NoKeys> {
        let missing = |name| NoKeys(format!("the variable {name} is not set"));
        let text = |name: &'static str| self.0.text(name).ok_or_else(|| missing(name));
        let found = Credentials::new(text(ACCESS_KEY)?, text(SECRET_KEY)?);
        Ok(match self.0.text(SESSION_TOKEN) {
            Some(token) => found.with_session_token(token),
            None => found,
        })
    }
}

impl CredentialSource for EnvironmentCredentials {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin(async { Ok(self.find()?) })
    }
}

/// The keys that other programs find too: the ones of [`EnvironmentCredentials`], and without them the ones of a [`Profile`].
///
/// Half a key in the environment is an error, because the program would use another identity than the person expects.
#[derive(Debug, Clone)]
pub struct UsualCredentials {
    environment: EnvironmentCredentials,
    profile: Profile,
}

impl UsualCredentials {
    /// Looks into these settings for each request, and then into this profile.
    #[must_use]
    pub fn new(settings: &Settings, profile: Profile) -> Self {
        Self {
            environment: EnvironmentCredentials::new(settings),
            profile,
        }
    }

    fn find(&self) -> Result<Credentials, NoKeys> {
        let has_key = self.environment.0.first(&[ACCESS_KEY, SECRET_KEY]);
        if has_key.is_some() {
            return self.environment.find();
        }
        let found = self.profile.keys();
        found.map_err(|NoKeys(why)| {
            NoKeys(format!(
                "the variables {ACCESS_KEY} and {SECRET_KEY} are not set, and {why}"
            ))
        })
    }
}

impl CredentialSource for UsualCredentials {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin(async { Ok(self.find()?) })
    }
}

/// Why one of the sources of this crate has no keys. The text has no secret, so a client can show it.
#[derive(Debug)]
pub(crate) struct NoKeys(pub(crate) String);

impl fmt::Display for NoKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for NoKeys {}
