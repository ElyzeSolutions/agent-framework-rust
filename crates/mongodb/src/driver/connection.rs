//! From settings to a client.

use agent_framework_core::Secret;
use agent_framework_types::{Error, ErrorKind, Result};
use mongodb::Client;
use mongodb::options::ClientOptions;

use super::MongoError;

/// The error for a setting that is not there. `prefix` is the one of the variables.
#[must_use]
pub fn missing_setting(prefix: &str, name: &str) -> Error {
    let text = format!(
        "The setting '{name}' is missing. Give it to the settings or set {prefix}{}.",
        name.to_ascii_uppercase()
    );
    Error::new(ErrorKind::SettingNotFound, text)
}

/// Reads a connection string and makes a client of it. `change` can set more options, or refuse some.
///
/// It asks the DNS for an address with `mongodb+srv`. The first operation connects.
///
/// # Errors
///
/// The connection string or an option is not possible. The error never has the text of the string, because the password is in it.
pub async fn connect(
    store: &str,
    uri: &Secret,
    change: impl FnOnce(&mut ClientOptions) -> Result<()>,
) -> Result<Client> {
    let failed = |error| MongoError::of_driver(store, error);
    let options = ClientOptions::parse(uri.expose()).await;
    let mut options = options.map_err(failed)?;
    change(&mut options)?;
    Ok(Client::with_options(options).map_err(failed)?)
}
