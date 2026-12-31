//! Where settings come from when the program does not give them.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use agent_framework_core::types::{Error, ErrorKind, Result};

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

    fn get(&self, name: &str) -> Option<String> {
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

/// Where a client reads the settings that the program does not give: a file, and the environment behind it.
///
/// Clients of other services with the same API use it too, so all of them read a file in the same way.
pub struct Sources {
    file: BTreeMap<String, String>,
    environment: Environment,
}

impl Sources {
    /// Reads the file, when there is one.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn open(file: Option<&Path>, environment: Environment) -> Result<Self> {
        let file = match file {
            None => BTreeMap::new(),
            Some(path) => {
                let text = std::fs::read_to_string(path).map_err(|error| {
                    let text = format!("The file '{}' cannot be read.", path.display());
                    Error::new(ErrorKind::SettingNotFound, text).with_source(error)
                })?;
                text.lines().filter_map(read_line).collect()
            }
        };
        Ok(Self { file, environment })
    }

    /// The first value for one of these names. An empty value counts as missing.
    pub(super) fn first(&self, names: &[&str]) -> Option<String> {
        names.iter().find_map(|name| self.get(name))
    }

    /// The value for this name. An empty value counts as missing.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        let own = self.file.get(name).filter(|value| !value.is_empty());
        let environment = || self.environment.get(name).filter(|value| !value.is_empty());
        own.cloned().or_else(environment)
    }
}

/// A value can be a secret, so only the names are shown.
impl fmt::Debug for Sources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.file.keys().collect();
        f.debug_struct("Sources")
            .field("file", &names)
            .field("environment", &self.environment)
            .finish()
    }
}

/// Reads `NAME=value`. The value can have quotes, and `export` can be before the name.
fn read_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    let line = line.strip_prefix("export ").unwrap_or(line);
    let (name, value) = line.split_once('=').filter(|_| !line.starts_with('#'))?;
    let value = value.trim();
    let quoted = |quote: char| value.strip_prefix(quote)?.split_once(quote);
    let value = match quoted('"').or_else(|| quoted('\'')) {
        Some((inside, _)) => inside,
        None if value.starts_with('#') => "",
        None => value.split(" #").next().unwrap_or_default().trim_end(),
    };
    Some((name.trim().to_owned(), value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usual_lines_of_a_file() {
        let read = |line| read_line(line).map(|(name, value)| format!("{name}|{value}"));
        for (line, expected) in [
            ("A=1", Some("A|1")),
            (" export A = one two # note", Some("A|one two")),
            ("A=\"one # two\" # note", Some("A|one # two")),
            ("A='it=is'", Some("A|it=is")),
            ("A=", Some("A|")),
            ("A= # note", Some("A|")),
            ("A=x#y", Some("A|x#y")),
            ("# A=1", None),
            ("", None),
            ("A", None),
        ] {
            assert_eq!(read(line).as_deref(), expected, "{line}");
        }
    }
}
