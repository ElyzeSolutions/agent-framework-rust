//! One command in a shell of its own.

use std::fmt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::process::Command;

use super::buffer::OutputLimits;
use super::capture::{CaptureOptions, Captured, capture};
use super::host::{Names, Variables};
use super::resolve::is_powershell;
use super::{ShellError, ShellResult};
use crate::process::Process;

/// Lets PowerShell write UTF-8. The older one on Windows uses another code page.
pub(super) const POWERSHELL_UTF8: &str =
    "$OutputEncoding = [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false);";

/// Where and how long a single command runs.
#[derive(Clone, Default)]
pub struct StatelessOptions {
    /// The working directory. Without one it is the directory of this process.
    pub workdir: Option<PathBuf>,
    /// All variables of the shell. Without them it gets the ones of this process.
    pub variables: Option<Variables>,
    /// The time for the command. After it the whole tree of the command ends.
    pub timeout: Option<Duration>,
    /// How much of each output is kept.
    pub limits: OutputLimits,
}

impl fmt::Debug for StatelessOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatelessOptions")
            .field("workdir", &self.workdir)
            .field("variables", &Names(self.variables.as_ref()))
            .field("timeout", &self.timeout)
            .field("limits", &self.limits)
            .finish()
    }
}

/// Runs a command as the last argument of a new shell.
///
/// The command gets no input, so it cannot read what a person types into the program. When this future is dropped, the shell and everything
/// that it started end. When the command ends in time, programs that it left in the background without its outputs go on.
///
/// # Errors
///
/// A limit is 0, the shell cannot start, or an output cannot be read.
pub async fn run_stateless(
    shell: &[String],
    command: &str,
    options: &StatelessOptions,
) -> Result<ShellResult, ShellError> {
    let mut arguments = shell.to_vec();
    arguments.push(if is_powershell(shell) {
        format!("{POWERSHELL_UTF8} {command}")
    } else {
        command.to_owned()
    });
    let mut program = program(
        &arguments,
        options.workdir.as_ref(),
        options.variables.as_ref(),
    )?;
    program.stdin(Stdio::null());
    run_program(program, options.timeout, options.limits).await
}

/// Runs a program to its end.
pub(super) async fn run_program(
    mut program: Command,
    timeout: Option<Duration>,
    limits: OutputLimits,
) -> Result<ShellResult, ShellError> {
    limits.check()?;
    let started = Instant::now();
    program.stdout(Stdio::piped()).stderr(Stdio::piped());
    let start = Process::start(program);
    let (process, pipes) = start.map_err(ShellError::io("the shell did not start"))?;
    let options = CaptureOptions {
        timeout,
        limits,
        ..CaptureOptions::default()
    };
    let captured = capture(&process, pipes.stdout, pipes.stderr, options).await;
    let captured = captured.map_err(ShellError::io("the output of the shell cannot be read"))?;
    process.release();
    Ok(result(&captured, process.exit_code(), started.elapsed()))
}

pub(super) fn result(
    captured: &Captured,
    exit_code: Option<i32>,
    duration: Duration,
) -> ShellResult {
    let (stdout, stdout_cut) = captured.stdout.format();
    let (stderr, stderr_cut) = captured.stderr.format();
    ShellResult {
        stdout,
        stderr,
        exit_code: exit_code.unwrap_or(-1),
        duration,
        truncated: stdout_cut || stderr_cut,
        timed_out: captured.timed_out,
    }
}

/// A command from its arguments, its directory and exactly these variables.
pub(super) fn program(
    arguments: &[String],
    workdir: Option<&PathBuf>,
    variables: Option<&Variables>,
) -> Result<Command, ShellError> {
    let Some((program, rest)) = arguments.split_first() else {
        let text = "the shell must have a path";
        return Err(ShellError::Execution(text.to_owned()));
    };
    let mut command = Command::new(program);
    command.args(rest);
    if let Some(workdir) = workdir {
        command.current_dir(workdir);
    }
    if let Some(variables) = variables {
        command.env_clear().envs(variables);
    }
    Ok(command)
}
