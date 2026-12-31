//! Starts the Python programs of this module.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use agent_framework_core::types::{Letters, spaced_json};
use serde_json::Value;
use tokio::process::Command;

use super::CodeActError;
use crate::shell::host::{Host, Variables};
use crate::shell::parts::require_full_path;

/// Without these, Python on Windows does not always find its own library.
const WINDOWS_NAMES: [&str; 6] = [
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
];

/// A Python program that talks over its input and its outputs.
#[derive(Debug, Clone)]
pub(super) enum Script {
    /// One of this crate. It goes over the input and is never a file: the code of the model could change a file.
    Own {
        /// Reads the program from the first line of the input and runs it.
        start: &'static str,
        text: &'static str,
    },
    /// One of the program that uses this crate.
    File(PathBuf),
}

impl Script {
    /// At its end it says so and waits. A program in a session of its own can be found only as long as its parent lives.
    pub(super) const RUNNER: Self = Self::Own {
        start: "import json,sys\ntry:\n    \
            exec(compile(json.loads(sys.stdin.readline()),'runner.py','exec'))\nfinally:\n    \
            print(json.dumps({'type':'end'}),file=sys.__stdout__,flush=True)\n    sys.stdin.read()",
        text: include_str!("python/runner.py"),
    };
    pub(super) const VALIDATOR: Self = Self::Own {
        start: "import json,sys\nexec(compile(json.loads(sys.stdin.readline()),'validator.py','exec'))",
        text: include_str!("python/validator.py"),
    };

    /// The command with pipes for everything. `-I` keeps Python away from the working directory and from its own variables.
    pub(super) fn command(&self, python: &Path) -> Command {
        let mut command = Command::new(python);
        command.arg("-I");
        match self {
            Self::Own { start, .. } => command.arg("-c").arg(start),
            Self::File(path) => command.arg(path),
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// The first bytes of the input, with this request at the end.
    pub(super) fn input(&self, request: &Value) -> String {
        let mut input = match self {
            Self::Own { text, .. } => line(&Value::from(*text)),
            Self::File(_) => String::new(),
        };
        input.push_str(&line(request));
        input
    }
}

/// A message for Python. It has only ASCII, because the variables of the program decide how Python reads other letters.
pub(super) fn line(message: &Value) -> String {
    let mut line = spaced_json(message, Letters::Ascii, false);
    line.push('\n');
    line
}

/// Checks that the program chose one file, and that this file is there. `PATH` and the working directory never decide it.
///
/// # Errors
///
/// The path is not complete, or there is no such file.
pub fn check_python(python: &Path, host: &dyn Host) -> Result<(), CodeActError> {
    let text = python.to_string_lossy();
    require_full_path(&text, "The path of Python", host)
        .map_err(|error| CodeActError::Options(error.to_string()))?;
    if host.is_file(&text) || python.is_file() {
        return Ok(());
    }
    Err(CodeActError::MissingPython(python.to_owned()))
}

/// The variables that the code gets: these, and on Windows the few that Python needs.
#[must_use]
pub fn code_variables(environment: &Variables, host: &dyn Host) -> Variables {
    let mut variables = environment.clone();
    if !host.is_windows() {
        return variables;
    }
    let is = |name: &OsStr, other: &str| name.eq_ignore_ascii_case(other);
    for (name, value) in host.variables() {
        let is_needed = WINDOWS_NAMES.iter().any(|needed| is(&name, needed));
        let is_set = name
            .to_str()
            .is_some_and(|name| environment.keys().any(|set| is(set, name)));
        if is_needed && !is_set && !value.is_empty() {
            variables.insert(name, value);
        }
    }
    variables
}
