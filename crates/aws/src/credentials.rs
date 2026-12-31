//! The keys, and where they come from.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::{Secret, Settings};
use agent_framework_transport::BoxFuture;

const ACCESS_KEY: &str = "AWS_ACCESS_KEY_ID";
const SECRET_KEY: &str = "AWS_SECRET_ACCESS_KEY";
const SESSION_TOKEN: &str = "AWS_SESSION_TOKEN";

/// Why there are no keys.
pub type CredentialError = Box<dyn Error + Send + Sync>;

/// The keys of one identity.
#[derive(Debug, Clone)]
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

impl<T: CredentialSource + ?Sized> CredentialSource for Arc<T> {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        (**self).credentials()
    }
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

    fn find(&self) -> Result<Credentials, CredentialError> {
        let text = |name: &'static str| self.0.text(name).ok_or(NoVariable(name));
        let found = Credentials::new(text(ACCESS_KEY)?, text(SECRET_KEY)?);
        Ok(match self.0.text(SESSION_TOKEN) {
            Some(token) => found.with_session_token(token),
            None => found,
        })
    }
}

impl CredentialSource for EnvironmentCredentials {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin(async { self.find() })
    }
}

#[derive(Debug)]
struct NoVariable(&'static str);

impl fmt::Display for NoVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the variable {} is not set", self.0)
    }
}

impl Error for NoVariable {}
