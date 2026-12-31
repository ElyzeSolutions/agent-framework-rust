//! How a program reaches the server.

use agent_framework_core::{Secret, Settings};
use agent_framework_types::Result;

/// The address of the server, the database, and a name for the logs of the server.
///
/// ```no_run
/// use agent_framework_core::Settings;
/// use agent_framework_mongodb::MongoSettings;
///
/// // What is not set here comes from the file, and then from variables such as `MONGODB_URI`.
/// let settings = Settings::new("MONGODB_").with_env_file("mongodb.env")?;
/// let settings = MongoSettings::new().database_name("travel").or_from(&settings)?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MongoSettings {
    /// The connection string. It holds the password.
    pub uri: Option<Secret>,
    /// The database.
    pub database_name: Option<String>,
    /// The name of the program. The server shows it in its logs.
    pub app_name: Option<String>,
}

impl MongoSettings {
    /// No settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The variables `MONGODB_URI`, `MONGODB_DATABASE_NAME` and `MONGODB_APP_NAME` of the process.
    ///
    /// # Errors
    ///
    /// Never today. A later setting can have a value that does not fit.
    pub fn from_environment() -> Result<Self> {
        Self::new().or_from(&Settings::new("MONGODB_"))
    }

    /// Sets the connection string.
    #[must_use]
    pub fn uri(mut self, uri: impl Into<Secret>) -> Self {
        self.uri = Some(uri.into());
        self
    }

    /// Sets the database.
    #[must_use]
    pub fn database_name(mut self, name: impl Into<String>) -> Self {
        self.database_name = Some(name.into());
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
            uri: settings.get("uri", self.uri)?,
            database_name: settings.get("database_name", self.database_name)?,
            app_name: settings.get("app_name", self.app_name)?,
        })
    }
}
