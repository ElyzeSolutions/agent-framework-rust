//! What the model reads about its shell.

use super::{ShellEnvironment, ShellFamily};

const POWERSHELL: &str = r"Use PowerShell idioms, NOT bash:
- Set environment variables with `$env:NAME = 'value'` (NOT `NAME=value`).
- Change directory with `Set-Location` or `cd`. Paths use `\` separators.
- Reference environment variables as `$env:NAME` (NOT `$NAME`).
- The system temp directory is `[System.IO.Path]::GetTempPath()` (NOT `/tmp`).
- Pipe to `Out-Null` to suppress output (NOT `> /dev/null`).";

const POSIX: &str = "Use POSIX shell idioms (bash/sh).
- Set environment variables for the next command with `export NAME=value`.
- Reference environment variables as `$NAME` or `${NAME}`.
- Paths use `/` separators.";

/// The usual instructions. A formatter of your own can start with them.
#[must_use]
pub fn default_instructions(environment: &ShellEnvironment) -> String {
    let (name, idioms) = match environment.family {
        ShellFamily::PowerShell => ("PowerShell", POWERSHELL),
        ShellFamily::Posix => ("POSIX shell", POSIX),
    };
    let version = environment.shell_version.as_deref();
    let version = version.map_or_else(String::new, |version| format!(" {version}"));
    let system = &environment.os_description;
    let mut lines = vec![
        "## Shell environment".to_owned(),
        format!("You are operating a {name}{version} session on {system}."),
        idioms.to_owned(),
    ];
    let directory = &environment.working_directory;
    if !directory.is_empty() {
        lines.push(format!("Working directory: {directory}"));
    }
    let mut installed = Vec::new();
    let mut missing = Vec::new();
    for (name, version) in &environment.tool_versions {
        match version {
            Some(version) => installed.push(format!("{name} ({version})")),
            None => missing.push(name.clone()),
        }
    }
    if !installed.is_empty() {
        lines.push(format!("Available CLIs: {}", installed.join(", ")));
    }
    if !missing.is_empty() {
        lines.push(format!("Not installed: {}", missing.join(", ")));
    }
    lines.join("\n")
}
