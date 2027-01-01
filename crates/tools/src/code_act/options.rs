//! What the program decides about local Python code.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::Tool;

use super::FileMount;
use crate::shell::host::{Names, Variables};

/// How long the code can run, and how much of its results is kept. These limits stop an accident. They are no wall against an attack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeActLimits {
    /// The time for the code, with the tools that it calls.
    pub timeout: Duration,
    /// The time for the check of the code.
    pub validation_timeout: Duration,
    /// The bytes of the normal output.
    pub stdout: usize,
    /// The bytes of the error output.
    pub stderr: usize,
    /// The bytes of the value of the last line as JSON. A longer value is an error.
    pub result: usize,
    /// The bytes of one written file.
    pub file: u64,
    /// The bytes of all written files together.
    pub all_files: u64,
}

impl Default for CodeActLimits {
    /// 30 seconds for the code and 10 for its check, 1 MiB for a file, and 10 MiB for everything else.
    fn default() -> Self {
        const MIB: usize = 1024 * 1024;
        Self {
            timeout: Duration::from_secs(30),
            validation_timeout: Duration::from_secs(10),
            stdout: 10 * MIB,
            stderr: 10 * MIB,
            result: 10 * MIB,
            file: MIB as u64,
            all_files: 10 * MIB as u64,
        }
    }
}

/// When a person must say yes before the code runs.
///
/// The default of this type is for the crates with a real sandbox. [`CodeActOptions`] has [`Always`](Self::Always).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum CodeActApproval {
    /// Always.
    Always,
    /// When a tool that the code can call needs it. Nobody can ask in the middle of the code, so the question comes before it.
    #[default]
    FromTools,
}

/// The check of the code before it runs. A list of your own replaces the usual one.
///
/// Some rules stay with every list: names that lead around the check, such as `__globals__`, are never allowed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidationOptions {
    /// Another program for the check. It gets the code and the lists as JSON on its input, and it ends with 0 when it allows the code.
    pub script: Option<PathBuf>,
    /// The modules that the code can import.
    pub allowed_imports: Option<Vec<String>>,
    /// The modules that it cannot import.
    pub blocked_imports: Option<Vec<String>>,
    /// The builtin functions that it can use.
    pub allowed_builtins: Option<Vec<String>>,
    /// The builtin functions that it cannot use.
    pub blocked_builtins: Option<Vec<String>>,
}

/// Options for [`CodeActProvider`](super::CodeActProvider) and [`code_function`](super::code_function).
#[derive(Clone)]
pub struct CodeActOptions {
    /// The limits.
    pub limits: CodeActLimits,
    /// The tools that the code can call with `await call_tool("name", ...)`.
    pub tools: Vec<Tool>,
    /// When a person must say yes. The default is always: this code can do whatever the program can do. Choose
    /// [`CodeActApproval::FromTools`] only when the program runs where the code can do no harm.
    pub approval: CodeActApproval,
    /// Whether the code sees why a tool failed. The text can hold data of the program, so the usual answer is only that it failed.
    pub detailed_errors: bool,
    /// The folders that the model knows. Files that the code writes there become part of the result.
    pub file_mounts: Vec<FileMount>,
    /// All variables of the code. It never gets the ones of this process, only on Windows a few that Python needs.
    pub environment: Variables,
    /// The working directory. Without one it is the directory of this process.
    pub working_directory: Option<PathBuf>,
    /// Another program that runs the code. It must speak the same messages as the usual one.
    pub runner_script: Option<PathBuf>,
    /// The check before the run. `None` runs every code: only do that inside of a strong sandbox.
    pub validation: Option<ValidationOptions>,
}

impl Default for CodeActOptions {
    /// The usual limits and the usual check, an approval for each run, and no tools, mounts and variables.
    fn default() -> Self {
        Self {
            limits: CodeActLimits::default(),
            tools: Vec::new(),
            approval: CodeActApproval::Always,
            detailed_errors: false,
            file_mounts: Vec::new(),
            environment: Variables::new(),
            working_directory: None,
            runner_script: None,
            validation: Some(ValidationOptions::default()),
        }
    }
}

impl fmt::Debug for CodeActOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tools: Vec<_> = self.tools.iter().map(Tool::name).collect();
        f.debug_struct("CodeActOptions")
            .field("limits", &self.limits)
            .field("tools", &tools)
            .field("approval", &self.approval)
            .field("detailed_errors", &self.detailed_errors)
            .field("file_mounts", &self.file_mounts)
            .field("environment", &Names(Some(&self.environment)))
            .field("working_directory", &self.working_directory)
            .field("runner_script", &self.runner_script)
            .field("validation", &self.validation)
            .finish()
    }
}
