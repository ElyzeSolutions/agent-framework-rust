//! Tells the model what shell it has.

use std::time::Duration;

use super::ShellMode;
use crate::shell::OutputLimits;
use crate::shell::search::program_name;

/// What the model must know to write a command that works here.
pub(super) fn describe(
    mode: ShellMode,
    shell: &[String],
    is_windows: bool,
    timeout: Option<Duration>,
    limits: OutputLimits,
    keeps_directory: bool,
) -> String {
    let intro = match mode {
        ShellMode::Persistent if keeps_directory => {
            "Execute a single shell command on the local machine and return its stdout, stderr, and exit code. \
             Commands run in a persistent session so `cd` and environment variables from previous calls are preserved. \
             Approval is required by default."
        }
        ShellMode::Persistent => {
            "Execute a single shell command on the local machine and return its stdout, stderr, and exit code. \
             Commands run in a persistent session so environment variables from previous calls are preserved, but each command \
             starts in the configured working directory: `cd` does not persist between calls. \
             Approval is required by default."
        }
        ShellMode::Stateless => {
            "Execute a single shell command on the local machine and return its stdout, stderr, and exit code. \
             Each command runs in a fresh subprocess, so `cd` and environment variables do not persist between calls. \
             Approval is required by default."
        }
    };
    let system = if is_windows {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        "POSIX"
    };
    let binary = shell.first().map_or("", String::as_str);
    let (name, syntax) = syntax(&program_name(binary));
    let timeout = timeout.map(|time| format!("Per-call timeout: {}s. ", time.as_secs_f64()));
    let timeout = timeout.unwrap_or_default();
    let OutputLimits { stdout, stderr } = limits;
    let limit = if stdout == stderr {
        format!("{stdout} bytes each")
    } else {
        format!("{stdout} bytes (stdout) and {stderr} bytes (stderr)")
    };
    format!(
        "{intro} Operating system: {system}. Shell: {name} (binary: '{binary}'). {syntax}{timeout}\
         Longer stdout and stderr are truncated to {limit} (head + tail)."
    )
}

fn syntax(program: &str) -> (&'static str, &'static str) {
    match program {
        "pwsh" | "powershell" => (
            "PowerShell",
            "Use PowerShell syntax, not bash or sh: `cd $env:TEMP` (not `cd /tmp`), `$env:VAR = 'x'` (not `export VAR=x`), \
             `$env:VAR` (not `$VAR`), `Get-ChildItem` (not `ls -la`), `Select-String` (not `grep`). ",
        ),
        "cmd" => ("cmd.exe", ""),
        "bash" => ("bash", "Use POSIX shell syntax. "),
        "sh" | "dash" | "ash" => (
            "POSIX sh",
            "Use POSIX shell syntax. This is a minimal POSIX sh: avoid features of bash such as `[[ ... ]]`, arrays, `<<<` \
             and `set -o pipefail`. ",
        ),
        _ => ("POSIX shell", ""),
    }
}
