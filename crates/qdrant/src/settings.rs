//! How a program reaches the server.

use agent_framework_core::{Secret, Settings};
use agent_framework_types::Result;

/// The address of the server and the key.
///
/// ```no_run
/// use agent_framework_core::Settings;
/// use agent_framework_qdrant::QdrantSettings;
///
/// // What is not set here comes from the file, and then from the variables `QDRANT_URL` and `QDRANT_API_KEY`.
/// let settings = Settings::new("QDRANT_").with_env_file("qdrant.env")?;
/// let settings = QdrantSettings::new().url("https://qdrant.example").or_from(&settings)?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QdrantSettings {
    /// The address. Without it the server is `http://localhost:6333`. An address without a port gets the port 6333.
    pub url: Option<String>,
    /// The key.
    pub api_key: Option<Secret>,
}

impl QdrantSettings {
    /// No settings: a server on this machine without a key.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The variables `QDRANT_URL` and `QDRANT_API_KEY` of the process.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn from_environment() -> Result<Self> {
        Self::new().or_from(&Settings::new("QDRANT_"))
    }

    /// Sets the address.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Sets the key.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.api_key = Some(key.into());
        self
    }

    /// Takes what is not set from here: `url` and `api_key`, each with the prefix of the settings.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn or_from(self, settings: &Settings) -> Result<Self> {
        Ok(Self {
            url: settings.get("url", self.url)?,
            api_key: settings.get("api_key", self.api_key)?,
        })
    }
}
