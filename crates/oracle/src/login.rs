//! How a connection finds its server and signs in.

use std::time::Duration;

use agent_framework_core::{BoxFuture, Secret, Settings};
use agent_framework_sql::not_empty;
use agent_framework_types::{Error, ErrorKind, Result};

/// What a new connection needs. A part that nobody has set is missing, and the driver says if it needs it.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Login {
    /// The address, for example `host:1521/service`, a whole descriptor, or a name of the file `tnsnames.ora`.
    pub dsn: Option<Secret>,
    /// The name of the user.
    pub user: Option<Secret>,
    /// The password of the user.
    pub password: Option<Secret>,
    /// A token instead of a name and a password. The store asks for it before each new connection.
    pub access_token: Option<AccessToken>,
    /// The folder with the file `ewallet.pem`.
    pub wallet_location: Option<String>,
    /// The password of the wallet.
    pub wallet_password: Option<Secret>,
    /// The folder with the file `tnsnames.ora`.
    pub config_dir: Option<String>,
    /// How long the server has to take the connection.
    pub connect_timeout: Duration,
    /// The longest silence of the server in one statement. `None`: no limit.
    pub query_timeout: Option<Duration>,
}

/// A token of a service for identities. It needs a connection with TLS.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AccessToken {
    /// The token.
    pub token: Secret,
    /// The key that proves who uses the token. Oracle Cloud needs it, and Microsoft Entra does not.
    pub private_key: Option<Secret>,
}

impl AccessToken {
    /// A token without a key.
    pub fn new(token: impl Into<Secret>) -> Self {
        Self {
            token: token.into(),
            private_key: None,
        }
    }

    /// Adds the private key of the token, as PEM.
    #[must_use]
    pub fn private_key(mut self, key: impl Into<Secret>) -> Self {
        self.private_key = Some(key.into());
        self
    }
}

/// Gives a token for a new connection.
pub(crate) type TokenSource = dyn Fn() -> BoxFuture<'static, Result<AccessToken>> + Send + Sync;

impl Login {
    /// Fills what the program did not say.
    pub(crate) fn complete(mut self, settings: &Settings) -> Result<Self> {
        self.dsn = not_empty(settings, "dsn", self.dsn)?;
        if self.dsn.is_none() {
            self.dsn = server(settings)?;
        }
        self.user = not_empty(settings, "user", self.user)?;
        self.password = not_empty(settings, "password", self.password)?;
        self.wallet_location = settings.get("wallet_location", self.wallet_location)?;
        self.wallet_password = settings.get("wallet_password", self.wallet_password)?;
        self.config_dir = settings.get("config_dir", self.config_dir)?;
        if let Some(seconds) = settings.get::<f64>("tcp_connect_timeout", None)? {
            let limit = Duration::try_from_secs_f64(seconds).ok();
            let limit = limit.filter(|limit| !limit.is_zero());
            self.connect_timeout = limit.ok_or_else(|| {
                let text = "tcp_connect_timeout must be a number of seconds above 0.";
                Error::new(ErrorKind::InvalidValue, text)
            })?;
        }
        Ok(self)
    }
}

/// The address from its parts.
fn server(settings: &Settings) -> Result<Option<Secret>> {
    let Some(host) = settings.text("host") else {
        return Ok(None);
    };
    let protocol = settings.text("protocol");
    let service = settings.text("service_name");
    let port = settings.get::<u16>("port", None)?.unwrap_or(1521);
    let (protocol, service) = (
        protocol.unwrap_or_else(|| "tcp".to_owned()),
        service.unwrap_or_default(),
    );
    for (name, text) in [
        ("host", &host),
        ("protocol", &protocol),
        ("service_name", &service),
    ] {
        // Else one part could say something about another one, for example where the server is.
        if text.contains(|sign: char| sign.is_whitespace() || "/?()=\"'\\@,;".contains(sign)) {
            let text = format!("{name} has a sign that does not belong into a name.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
    }
    let address = format!("{protocol}://{host}:{port}/{service}");
    Ok(Some(address.into()))
}
