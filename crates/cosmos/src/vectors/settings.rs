//! The settings of an account.

use agent_framework_core::types::Result;
use agent_framework_core::{Secret, Settings};

/// The address of the account, its key, and the names that a program often sets.
///
/// ```no_run
/// use agent_framework_core::Settings;
/// use agent_framework_cosmos::{CosmosSettings, CosmosStore};
///
/// // What is not set here comes from the file, and then from variables such as `AZURE_COSMOS_ENDPOINT`.
/// let settings = Settings::new("AZURE_COSMOS_").with_env_file("cosmos.env")?;
/// let settings = CosmosSettings::new().database_name("travel").or_from(&settings)?;
/// let store = CosmosStore::connect(&settings)?;
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CosmosSettings {
    /// The address, for example `https://example.documents.azure.com:443/`.
    pub endpoint: Option<String>,
    /// The database.
    pub database_name: Option<String>,
    /// The name for a collection whose definition has none. Give it to
    /// [`Collection::open`](agent_framework_vectors::Collection::open).
    pub container_name: Option<String>,
    /// The key of the account.
    pub key: Option<Secret>,
}

impl CosmosSettings {
    /// No settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The variables of the process: `AZURE_COSMOS_ENDPOINT`, `AZURE_COSMOS_DATABASE_NAME`, `AZURE_COSMOS_CONTAINER_NAME` and
    /// `AZURE_COSMOS_KEY`.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn from_environment() -> Result<Self> {
        Self::new().or_from(&Settings::new("AZURE_COSMOS_"))
    }

    /// Sets the address.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Sets the database.
    #[must_use]
    pub fn database_name(mut self, name: impl Into<String>) -> Self {
        self.database_name = Some(name.into());
        self
    }

    /// Sets the name for a collection whose definition has none.
    #[must_use]
    pub fn container_name(mut self, name: impl Into<String>) -> Self {
        self.container_name = Some(name.into());
        self
    }

    /// Sets the key of the account.
    #[must_use]
    pub fn key(mut self, key: impl Into<Secret>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Takes what is not set from here, each with the prefix of the settings.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn or_from(self, settings: &Settings) -> Result<Self> {
        Ok(Self {
            endpoint: settings.get("endpoint", self.endpoint)?,
            database_name: settings.get("database_name", self.database_name)?,
            container_name: settings.get("container_name", self.container_name)?,
            key: settings.get("key", self.key)?,
        })
    }
}
