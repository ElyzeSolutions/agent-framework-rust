//! Where a store finds its connection.

use std::path::PathBuf;

use agent_framework_core::{Environment, Secret, SettingValue, Settings};
use agent_framework_types::{Error, ErrorKind, Result};

/// The places for the settings of a store.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// A file with lines like `POSTGRES_CONNECTION_STRING=...`. It wins over the environment.
    pub env_file: Option<PathBuf>,
    /// The variables.
    pub environment: Environment,
}

impl Places {
    /// The settings with this prefix. It reads the file.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn settings(self, prefix: &str) -> Result<Settings> {
        let settings = Settings::new(prefix).with_environment(self.environment);
        match self.env_file {
            Some(path) => settings.with_env_file(path),
            None => Ok(settings),
        }
    }
}

/// A text for which an empty value is a mistake.
///
/// For other settings an empty text is the same as none. Here the next place could then send the records to another database than the
/// one that the program meant.
struct Address(Secret);

impl SettingValue for Address {
    fn read(text: &str) -> Option<Self> {
        Some(Self(text.into()))
    }
}

/// Finds the address of a database. An empty one is an error, and never a reason to look in the next place.
///
/// # Errors
///
/// The setting is missing or empty.
pub fn address(settings: &Settings, name: &str, given: Option<Secret>) -> Result<Secret> {
    match not_empty(settings, name, given)? {
        Some(address) => Ok(address),
        None => settings.required(name, None),
    }
}

/// Finds a part of an address or of a sign-in that can be missing. An empty one is an error, and never a reason to look in the next place.
///
/// # Errors
///
/// The setting is empty.
pub fn not_empty(settings: &Settings, name: &str, given: Option<Secret>) -> Result<Option<Secret>> {
    let found = settings.get(name, given.map(Address))?;
    match found {
        Some(Address(text)) if text.expose().trim().is_empty() => {
            let text = format!("{name} must not be empty.");
            Err(Error::new(ErrorKind::InvalidValue, text))
        }
        found => Ok(found.map(|Address(text)| text)),
    }
}
