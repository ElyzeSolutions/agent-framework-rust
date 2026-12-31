//! What the shells ask the computer before they start a program.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Debug;
use std::path::Path;

/// The variables of a process.
pub type Variables = BTreeMap<OsString, OsString>;

/// Shows only the names of variables. The values can be secrets.
pub(crate) struct Names<'a>(pub(crate) Option<&'a Variables>);

impl Debug for Names<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(variables) => f.debug_set().entries(variables.keys()).finish(),
            None => f.write_str("inherited"),
        }
    }
}

/// The computer as the search for a shell sees it. [`ThisHost`] is the real one. Another one is useful for a test.
pub trait Host: Debug + Send + Sync {
    /// Whether the rules of Windows hold.
    fn is_windows(&self) -> bool;

    /// All variables that a new program inherits. They are read again for each new shell.
    fn variables(&self) -> Variables;

    /// Whether a file is there.
    fn is_file(&self, path: &str) -> bool;

    /// Whether a file is there and can run.
    fn is_program(&self, path: &str) -> bool;

    /// One variable. A value that is no text counts as missing.
    fn variable(&self, name: &str) -> Option<String> {
        let value = self.variables().remove(OsStr::new(name))?;
        value.into_string().ok()
    }
}

/// This computer and this process.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThisHost;

impl Host for ThisHost {
    fn is_windows(&self) -> bool {
        cfg!(windows)
    }

    fn variables(&self) -> Variables {
        std::env::vars_os().collect()
    }

    fn is_file(&self, path: &str) -> bool {
        Path::new(path).is_file()
    }

    fn is_program(&self, path: &str) -> bool {
        #[cfg(unix)]
        {
            use rustix::fs::{Access, access};
            Path::new(path).is_file() && access(path, Access::EXEC_OK).is_ok()
        }
        #[cfg(not(unix))]
        self.is_file(path)
    }

    fn variable(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}
