//! Settings of a client or a store: what the program says, then a file, then the environment.

mod environment;
mod file;
mod secret;
mod value;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_types::{Error, ErrorKind, Result};

pub use environment::Environment;
pub use secret::Secret;
pub use value::SettingValue;

/// Finds settings. The first place that has a value wins:
///
/// 1. the value that the program gives,
/// 2. the file, when there is one,
/// 3. the environment.
///
/// The variable of a setting is the prefix and the name in capital letters.
///
/// ```
/// use agent_framework_core::{Environment, Secret, Settings};
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let environment = Environment::empty().with("SHOP_API_KEY", "sk-1").with("SHOP_RETRIES", "3");
/// let settings = Settings::new("SHOP_").with_environment(environment);
/// let key: Secret = settings.required("api_key", None)?;
/// let retries: Option<u32> = settings.get("retries", Some(5))?;
/// assert_eq!((key.expose(), retries), ("sk-1", Some(5)));
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct Settings {
    prefix: String,
    file: Option<Arc<File>>,
    environment: Environment,
}

struct File {
    path: PathBuf,
    values: BTreeMap<String, String>,
}

/// Where a value was found. It names the place in an error.
enum Place<'a> {
    File(&'a Path),
    Variable,
}

impl Settings {
    /// Settings from the environment of the process. The prefix can be empty.
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            ..Self::default()
        }
    }

    /// Reads a file with lines like `NAME=value`. It wins over the environment.
    ///
    /// A value can have quotes, and then more than one line. `${NAME}` and `${NAME:-default}` stand for another value of the file or of
    /// the environment, so call [`with_environment`](Self::with_environment) before this method. The file is UTF-8, or UTF-16 when it
    /// starts with a byte order mark.
    ///
    /// A program must trust this file, because it can name the address that gets the key.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn with_env_file(mut self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = std::fs::read(path).and_then(file::decode);
        let text = text.map_err(|error| {
            let text = format!("The file '{}' cannot be read.", path.display());
            Error::new(ErrorKind::SettingNotFound, text).with_source(error)
        })?;
        self.file = Some(Arc::new(File {
            path: path.to_owned(),
            values: file::read(&text, &self.environment),
        }));
        Ok(self)
    }

    /// Uses other variables than the ones of the process.
    #[must_use]
    pub fn with_environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// The names in the `.env` file, without their values.
    pub fn names_in_file(&self) -> impl Iterator<Item = &str> {
        let names = self.file.iter().flat_map(|file| file.values.keys());
        names.map(String::as_str)
    }

    /// The same places with another prefix.
    #[must_use]
    pub fn with_prefix(&self, prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            ..self.clone()
        }
    }

    /// The name of the variable for a setting.
    #[must_use]
    pub fn variable(&self, name: &str) -> String {
        format!("{}{}", self.prefix, name.to_ascii_uppercase())
    }

    /// Finds a setting. `given` is the value of the program and wins; the other places are not read then.
    ///
    /// # Errors
    ///
    /// The first place that has the setting has a value that does not fit the type. The error names the place and never the value.
    pub fn get<T: SettingValue>(&self, name: &str, given: Option<T>) -> Result<Option<T>> {
        if given.is_some() {
            return Ok(given);
        }
        let variable = self.variable(name);
        let Some((text, place)) = self.find(&variable, T::EMPTY_IS_MISSING) else {
            return Ok(None);
        };
        // The error must not hold the value: a key can be in the wrong variable.
        T::read(&text).map(Some).ok_or_else(|| {
            let place = match place {
                Place::File(path) => format!(".env file '{}'", path.display()),
                Place::Variable => format!("environment variable '{variable}'"),
            };
            let text = format!("Invalid value for setting '{name}' from {place}.");
            Error::new(ErrorKind::InvalidValue, text)
        })
    }

    /// The same as [`get`](Self::get), for a setting that must be there.
    ///
    /// # Errors
    ///
    /// The setting is missing, or its value does not fit the type.
    pub fn required<T: SettingValue>(&self, name: &str, given: Option<T>) -> Result<T> {
        self.get(name, given)?.ok_or_else(|| {
            let text = format!(
                "Required setting '{name}' was not provided. Set it via the '{name}' parameter or the '{}' environment variable.",
                self.variable(name)
            );
            Error::new(ErrorKind::SettingNotFound, text)
        })
    }

    /// The first of these settings that is there, as a text. An empty text counts as missing.
    #[must_use]
    pub fn first(&self, names: &[&str]) -> Option<String> {
        names.iter().find_map(|name| self.text(name))
    }

    /// One setting as a text. An empty text counts as missing.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<String> {
        self.find(&self.variable(name), true).map(|(text, _)| text)
    }

    fn find(&self, variable: &str, skip_empty: bool) -> Option<(String, Place<'_>)> {
        let is_there = |text: &String| !(skip_empty && text.is_empty());
        let in_file = self.file.as_ref().and_then(|file| {
            let text = file.values.get(variable).filter(|text| is_there(text))?;
            Some((text.clone(), Place::File(&file.path)))
        });
        in_file.or_else(|| {
            let text = self.environment.get(variable).filter(is_there)?;
            Some((text, Place::Variable))
        })
    }
}

/// Only names are shown, because a value can be a secret.
impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("prefix", &self.prefix)
            .field("file", &self.file.as_ref().map(|file| &file.path))
            .field("environment", &self.environment)
            .finish_non_exhaustive()
    }
}

/// Checks settings that exclude each other: exactly one of them must be there. Returns its name.
///
/// # Errors
///
/// None of them is there, or more than one.
pub fn exactly_one<'a>(settings: &[(&'a str, bool)]) -> Result<&'a str> {
    let list = |names: Vec<&str>| {
        let names: Vec<_> = names.iter().map(|name| format!("'{name}'")).collect();
        names.join(", ")
    };
    let all = list(settings.iter().map(|(name, _)| *name).collect());
    let set: Vec<_> = settings.iter().filter(|(_, is_set)| *is_set).collect();
    let text = match set.as_slice() {
        [(name, _)] => return Ok(name),
        [] => format!("Exactly one of {all} must be provided, but none was set."),
        set => format!(
            "Only one of {all} may be provided, but multiple were set: {}.",
            list(set.iter().map(|(name, _)| *name).collect())
        ),
    };
    Err(Error::new(ErrorKind::SettingNotFound, text))
}
