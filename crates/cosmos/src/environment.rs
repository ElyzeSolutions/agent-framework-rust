//! Where settings come from when the program does not give them.

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};

/// The environment variables that a store reads.
#[derive(Clone, Default)]
pub struct Environment(Option<BTreeMap<String, String>>);

impl Environment {
    /// The variables of the process. This is the default.
    #[must_use]
    pub fn process() -> Self {
        Self(None)
    }

    /// No variables. The store sees only what you give it, whatever the process has.
    #[must_use]
    pub fn empty() -> Self {
        Self(Some(BTreeMap::new()))
    }

    /// Adds a variable. An environment of the process becomes an empty one first.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let own = self.0.get_or_insert_default();
        own.insert(name.into(), value.into());
        self
    }

    /// The value of a variable. An empty one counts as missing.
    pub(crate) fn get(&self, name: &str) -> Option<String> {
        let value = match &self.0 {
            None => std::env::var(name).ok(),
            Some(own) => own.get(name).cloned(),
        };
        value.filter(|value| !value.is_empty())
    }

    /// The value of the program, else the first variable that has one.
    pub(crate) fn resolve(&self, given: Option<String>, names: &[&str]) -> Option<String> {
        let given = given.filter(|value| !value.is_empty());
        given.or_else(|| names.iter().find_map(|name| self.get(name)))
    }

    /// The same for a setting that must have a value.
    pub(crate) fn require(
        &self,
        setting: &str,
        given: Option<String>,
        names: &[&str],
    ) -> Result<String> {
        self.resolve(given, names).ok_or_else(|| {
            let text = format!(
                "The setting '{setting}' is missing. Give it to the builder or set {}.",
                names.join(" or ")
            );
            Error::new(ErrorKind::SettingNotFound, text)
        })
    }
}

/// A value can be a secret, so only the names are shown.
impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            None => f.write_str("Environment(process)"),
            Some(own) => f.debug_set().entries(own.keys()).finish(),
        }
    }
}
