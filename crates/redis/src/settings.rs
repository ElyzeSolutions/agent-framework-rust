//! Where the server is.

use agent_framework_core::{Secret, SettingValue, Settings};
use agent_framework_types::{Error, ErrorKind, Result};
use redis::{ConnectionInfo, IntoConnectionInfo};

use crate::error::wrong;

const LOCAL: &str = "redis://localhost:6379";
/// The options in an address that somebody reads.
const OPTIONS: [&str; 6] = [
    "db",
    "encoding",
    "encoding_errors",
    "pass",
    "protocol",
    "user",
];

/// The address of the server.
///
/// ```
/// use agent_framework_core::Settings;
/// use agent_framework_redis::RedisSettings;
///
/// // Without an address here, it comes from the settings: from a file, or from the variable `REDIS_URL`.
/// let settings = RedisSettings::new().url("rediss://user:password@cache.example.com:6380");
/// let settings = settings.or_from(&Settings::new("REDIS_"))?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RedisSettings {
    /// The address, for example `redis://localhost:6379`. `rediss` means TLS. It can hold the password.
    pub url: Option<Secret>,
}

/// An address from a file or a variable. An empty one is an error: the program must not go to the local server by mistake.
struct Address(Secret);

impl SettingValue for Address {
    fn read(text: &str) -> Option<Self> {
        Some(Self(Secret::from(text)))
    }
}

impl RedisSettings {
    /// No address. That means `redis://localhost:6379`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The variable `REDIS_URL` of the process.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn from_environment() -> Result<Self> {
        Self::new().or_from(&Settings::new("REDIS_"))
    }

    /// Sets the address.
    #[must_use]
    pub fn url(mut self, url: impl Into<Secret>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Takes the address from here when it is not set, with the prefix of the settings.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn or_from(self, settings: &Settings) -> Result<Self> {
        let url = settings.get("url", self.url.map(Address))?;
        Ok(Self {
            url: url.map(|Address(url)| url),
        })
    }

    /// Reads the address. No message repeats it, because it can hold a password.
    pub(crate) fn read(&self) -> Result<ConnectionInfo> {
        read(self.url.as_ref().map_or(LOCAL, Secret::expose))
    }
}

fn read(address: &str) -> Result<ConnectionInfo> {
    let Some(url) = redis::parse_redis_url(address) else {
        return wrong(
            "The url of Redis is not valid. It begins with redis://, rediss:// or unix://.",
        );
    };
    let mut database = None;
    for (name, value) in url.query_pairs() {
        match &*name {
            "db" => {
                let number = value.parse::<i64>();
                database = Some(number.or_else(|_| wrong("The url of Redis has a wrong db."))?);
            }
            // Rust has only this one.
            "encoding" if matches!(&*value.to_ascii_lowercase(), "utf-8" | "utf8" | "utf_8") => {}
            "encoding_errors" if value == "strict" => {}
            "encoding" | "encoding_errors" => {
                return wrong("The url of Redis can only have strict UTF-8 as its encoding.");
            }
            name if OPTIONS.contains(&name) => {}
            // An option that nobody reads can be the one for the safety of the connection.
            _ => {
                return wrong(format!(
                    "The url of Redis has an unknown option. Known are {}.",
                    OPTIONS.join(", ")
                ));
            }
        }
    }
    let info = url.into_connection_info().map_err(|error| {
        // Its text can repeat a part of the address, for example the end of a password with a slash.
        let text = "The url of Redis is not valid. Check the host, the port, the number of the database and the protocol.";
        let _ = error;
        Error::new(ErrorKind::InvalidValue, text)
    })?;
    Ok(match database {
        Some(database) => {
            let redis = info.redis_settings().clone().set_db(database);
            info.set_redis_settings(redis)
        }
        None => info,
    })
}
