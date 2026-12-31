//! The settings of a search service.

use agent_framework_core::{Secret, Settings};
use agent_framework_types::Result;

/// The address of the service, the key, and the names that a program often sets.
///
/// ```no_run
/// use agent_framework_core::Settings;
/// use agent_framework_azure_ai_search::AzureSearchSettings;
///
/// // What is not set here comes from the file, and then from variables such as `AZURE_SEARCH_ENDPOINT`.
/// let settings = Settings::new("AZURE_SEARCH_").with_env_file("search.env")?;
/// let settings = AzureSearchSettings::new().index_name("hotels").or_from(&settings)?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AzureSearchSettings {
    /// The address, for example `https://example.search.windows.net`.
    pub endpoint: Option<String>,
    /// The key.
    pub api_key: Option<Secret>,
    /// The index of a context provider.
    pub index_name: Option<String>,
    /// The knowledge base of a context provider.
    pub knowledge_base_name: Option<String>,
}

impl AzureSearchSettings {
    /// No settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The variables of the process: `AZURE_SEARCH_ENDPOINT`, `AZURE_SEARCH_API_KEY`, `AZURE_SEARCH_INDEX_NAME` and
    /// `AZURE_SEARCH_KNOWLEDGE_BASE_NAME`.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn from_environment() -> Result<Self> {
        Self::new().or_from(&Settings::new("AZURE_SEARCH_"))
    }

    /// Sets the address.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Sets the key.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.api_key = Some(key.into());
        self
    }

    /// Sets the index of a context provider.
    #[must_use]
    pub fn index_name(mut self, name: impl Into<String>) -> Self {
        self.index_name = Some(name.into());
        self
    }

    /// Sets the knowledge base of a context provider.
    #[must_use]
    pub fn knowledge_base_name(mut self, name: impl Into<String>) -> Self {
        self.knowledge_base_name = Some(name.into());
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
            api_key: settings.get("api_key", self.api_key)?,
            index_name: settings.get("index_name", self.index_name)?,
            knowledge_base_name: settings.get("knowledge_base_name", self.knowledge_base_name)?,
        })
    }
}
