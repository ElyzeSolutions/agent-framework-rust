//! Settings that the program does not give. They come from the environment.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Settings};

/// The value of the program, else the first variable that has one. An empty text counts as missing.
pub(crate) fn resolve(
    environment: &Environment,
    given: Option<String>,
    names: &[&str],
) -> Option<String> {
    let given = given.filter(|value| !value.is_empty());
    let settings = || Settings::new("").with_environment(environment.clone());
    given.or_else(|| settings().first(names))
}

/// The same for a setting that must have a value.
pub(crate) fn require(
    environment: &Environment,
    setting: &str,
    given: Option<String>,
    names: &[&str],
) -> Result<String> {
    resolve(environment, given, names).ok_or_else(|| {
        let text = format!(
            "The setting '{setting}' is missing. Give it to the builder or set {}.",
            names.join(" or ")
        );
        Error::new(ErrorKind::SettingNotFound, text)
    })
}
