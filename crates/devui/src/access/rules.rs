//! The rules of one server.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Secret};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::host::is_own_computer;

/// The variable with the token, when the program gives none.
pub const TOKEN_VARIABLE: &str = "DEVUI_AUTH_TOKEN";

/// How a caller signs in.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum SignIn {
    /// With the token of [`TOKEN_VARIABLE`]. Without the variable, a server on the own computer makes a new token at each start.
    #[default]
    Automatic,
    /// With this token.
    Token(Secret),
    /// Nobody signs in. Only a server on the own computer can do this.
    Off,
}

/// The rules of one server: its address, its token, and the pages that may read its answers.
#[derive(Debug, Clone)]
pub struct Access {
    host: String,
    token: Option<Secret>,
    is_new_token: bool,
    origins: Vec<String>,
}

impl Access {
    /// Checks the rules for this address.
    ///
    /// # Errors
    ///
    /// Other computers reach the address, and there is no token of the program.
    pub fn new(host: &str, sign_in: SignIn, environment: &Environment) -> Result<Self> {
        let is_own = is_own_computer(host);
        let from_variable = || {
            let token = environment.get(TOKEN_VARIABLE);
            token.filter(|token| !token.is_empty()).map(Secret::from)
        };
        let given = match sign_in {
            SignIn::Off if is_own => {
                return Ok(Self::with(host, None, false));
            }
            SignIn::Off => {
                return Err(wrong(
                    "DevUI authentication cannot be disabled for non-loopback hosts. Use 127.0.0.1 or localhost for work \
                     without a token, or give a token with DEVUI_AUTH_TOKEN or auth_token.",
                ));
            }
            SignIn::Token(token) if !token.is_empty() => Some(token),
            SignIn::Token(_) | SignIn::Automatic => from_variable(),
        };
        match given {
            Some(token) => Ok(Self::with(host, Some(token), false)),
            None if is_own => Ok(Self::with(host, Some(new_token()), true)),
            None => Err(wrong(
                "DEVUI_AUTH_TOKEN or auth_token is required when DevUI is bound to a non-loopback host.",
            )),
        }
    }

    fn with(host: &str, token: Option<Secret>, is_new_token: bool) -> Self {
        Self {
            host: host.to_owned(),
            token,
            is_new_token,
            origins: Vec::new(),
        }
    }

    /// Lets pages of these addresses read the answers, for example `http://localhost:5173`.
    #[must_use]
    pub fn with_origins(mut self, origins: Vec<String>) -> Self {
        self.origins = origins;
        self
    }

    /// The address on which the server listens.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The token, when a caller needs one.
    #[must_use]
    pub const fn token(&self) -> Option<&Secret> {
        self.token.as_ref()
    }

    /// The server made the token itself, so the developer has to see it.
    #[must_use]
    pub const fn is_new_token(&self) -> bool {
        self.is_new_token
    }

    /// Only the own computer reaches the server.
    #[must_use]
    pub fn is_own_computer(&self) -> bool {
        is_own_computer(&self.host)
    }

    /// The other pages that may read the answers.
    #[must_use]
    pub fn origins(&self) -> &[String] {
        &self.origins
    }

    /// True for the right token. The time says nothing about a wrong one.
    #[must_use]
    pub fn is_token(&self, given: &str) -> bool {
        // The hash of a guess tells nothing about the hash of the token, so the place of the first difference does not help.
        let hash = |text: &str| Sha256::digest(text.as_bytes());
        self.token
            .as_ref()
            .is_none_or(|token| hash(token.expose()) == hash(given))
    }
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

pub(crate) fn new_token() -> Secret {
    let part = || Uuid::new_v4().simple().to_string();
    Secret::from(format!("{}{}", part(), part()))
}
