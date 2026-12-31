//! How a program reaches the service.

use agent_framework_core::{Secret, Settings};
use agent_framework_types::Result;

/// The address of the service, the database, and names.
///
/// ```no_run
/// use agent_framework_core::Settings;
/// use agent_framework_documentdb::DocumentDbSettings;
///
/// // What is not set here comes from the file, and then from variables such as `AZURE_DOCUMENTDB_CONNECTION_STRING`.
/// let settings = Settings::new("AZURE_DOCUMENTDB_").with_env_file("documentdb.env")?;
/// let settings = DocumentDbSettings::new().database_name("travel").or_from(&settings)?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentDbSettings {
    /// The connection string. It holds the password.
    pub connection_string: Option<Secret>,
    /// The database.
    pub database_name: Option<String>,
    /// The name for a collection whose definition has none. Give it to
    /// [`Collection::open`](agent_framework_vectors::Collection::open).
    pub collection_name: Option<String>,
    /// The name of the program in the logs of the service. Only the program sets it.
    pub app_name: Option<String>,
}

impl DocumentDbSettings {
    /// No settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The variables `AZURE_DOCUMENTDB_CONNECTION_STRING`, `AZURE_DOCUMENTDB_DATABASE_NAME` and `AZURE_DOCUMENTDB_COLLECTION_NAME` of the
    /// process.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn from_environment() -> Result<Self> {
        Self::new().or_from(&Settings::new("AZURE_DOCUMENTDB_"))
    }

    /// Sets the connection string.
    #[must_use]
    pub fn connection_string(mut self, text: impl Into<Secret>) -> Self {
        self.connection_string = Some(text.into());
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
    pub fn collection_name(mut self, name: impl Into<String>) -> Self {
        self.collection_name = Some(name.into());
        self
    }

    /// Sets the name of the program.
    #[must_use]
    pub fn app_name(mut self, name: impl Into<String>) -> Self {
        self.app_name = Some(name.into());
        self
    }

    /// Takes what is not set from here, each with the prefix of the settings.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn or_from(self, settings: &Settings) -> Result<Self> {
        Ok(Self {
            connection_string: settings.get("connection_string", self.connection_string)?,
            database_name: settings.get("database_name", self.database_name)?,
            collection_name: settings.get("collection_name", self.collection_name)?,
            app_name: self.app_name,
        })
    }
}
