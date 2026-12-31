use std::collections::BTreeMap;
use std::fmt;

/// The environment variables that a client reads.
#[derive(Clone, Default)]
pub struct Environment(Option<BTreeMap<String, String>>);

impl Environment {
    /// The variables of the process. This is the default.
    #[must_use]
    pub fn process() -> Self {
        Self(None)
    }

    /// No variables. The client sees only what you give it, whatever the process has.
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

    /// The value of a variable.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        match &self.0 {
            None => std::env::var(name).ok(),
            Some(own) => own.get(name).cloned(),
        }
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
