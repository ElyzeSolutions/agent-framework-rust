//! Finds the shell and the arguments that it needs.

use super::ShellError;
use super::host::Host;
use super::search::{find_executable, program_name, require_full_path};

/// The variable that names another shell than the usual one.
const OVERRIDE: &str = "AGENT_FRAMEWORK_SHELL";

/// A shell that the program chooses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellCommand {
    /// One text that is split as a shell does it, for example `/bin/bash --noprofile`. On Windows a path with spaces needs double
    /// quotation marks, and `\` stays as it is.
    Line(String),
    /// The full path of the shell and its arguments, as they are.
    Arguments(Vec<String>),
}

impl From<&str> for ShellCommand {
    fn from(line: &str) -> Self {
        Self::Line(line.to_owned())
    }
}

impl From<Vec<String>> for ShellCommand {
    fn from(arguments: Vec<String>) -> Self {
        Self::Arguments(arguments)
    }
}

/// How a shell gets its commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// One shell reads all commands from its input.
    Session,
    /// Each command is the last argument of its own shell.
    Argument,
}

/// The full path of the shell and its arguments. With [`Input::Argument`] the caller adds the command at the end.
///
/// The first of these counts: `shell`, the variable `AGENT_FRAMEWORK_SHELL`, the usual shell of the system.
///
/// # Errors
///
/// The chosen shell has no full path, or there is no shell.
pub fn resolve_shell(
    shell: Option<&ShellCommand>,
    input: Input,
    host: &dyn Host,
) -> Result<Vec<String>, ShellError> {
    let failed = |text: String| ShellError::Execution(text);
    let windows = host.is_windows();
    let chosen = match shell {
        Some(ShellCommand::Line(line)) => Some((split(line, windows)?, "shell")),
        Some(ShellCommand::Arguments(arguments)) => Some((arguments.clone(), "shell")),
        None => match host.variable(OVERRIDE) {
            Some(line) => {
                Some((split(&line, windows)?, OVERRIDE)).filter(|(all, _)| !all.is_empty())
            }
            None => None,
        },
    };
    if let Some((mut arguments, source)) = chosen {
        let Some(program) = arguments.first() else {
            return Err(failed("shell override must not be empty".to_owned()));
        };
        require_full_path(program, source, host).map_err(|error| failed(error.to_string()))?;
        match input {
            Input::Session if is_cmd(&arguments) => {
                return Err(failed(
                    "cmd.exe cannot run a session. Use the stateless mode, PowerShell or a POSIX shell."
                        .to_owned(),
                ));
            }
            Input::Session => {}
            Input::Argument => add_command_flag(&mut arguments),
        }
        return Ok(arguments);
    }
    if windows {
        windows_shell(input, host)
    } else {
        posix_shell(input, host)
    }
}

fn windows_shell(input: Input, host: &dyn Host) -> Result<Vec<String>, ShellError> {
    let program = find_executable("pwsh", host).or_else(|| find_executable("powershell", host));
    let program = program.ok_or_else(|| {
        ShellError::Execution(format!(
            "Neither 'pwsh' nor 'powershell' was found on PATH. Install PowerShell 7+ or set {OVERRIDE}."
        ))
    })?;
    let mut arguments = vec![program];
    arguments.extend(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"].map(str::to_owned));
    if input == Input::Session {
        arguments.push("-".to_owned());
    }
    Ok(arguments)
}

fn posix_shell(input: Input, host: &dyn Host) -> Result<Vec<String>, ShellError> {
    let usual = ["/bin/bash", "/usr/bin/bash", "/bin/sh", "/usr/bin/sh"];
    let usual = usual.into_iter().find(|path| host.is_file(path));
    let program = usual
        .map(str::to_owned)
        .or_else(|| find_executable("sh", host))
        .ok_or_else(|| {
            ShellError::Execution(format!(
                "No POSIX shell found on PATH. Set {OVERRIDE} to override."
            ))
        })?;
    let options: &[&str] = match input {
        Input::Argument => &["-c"],
        Input::Session if program.ends_with("bash") => &["--noprofile", "--norc"],
        Input::Session => &[],
    };
    let mut arguments = vec![program];
    arguments.extend(options.iter().copied().map(str::to_owned));
    Ok(arguments)
}

/// Whether the first argument is PowerShell.
#[must_use]
pub fn is_powershell(arguments: &[String]) -> bool {
    let name = arguments.first().map(|program| program_name(program));
    matches!(name.as_deref(), Some("pwsh" | "powershell"))
}

pub(super) fn is_cmd(arguments: &[String]) -> bool {
    arguments
        .first()
        .is_some_and(|program| program_name(program) == "cmd")
}

/// Adds the option that makes the next argument a command, when it is not there. Without it a shell takes the command for a file name.
pub fn add_command_flag(arguments: &mut Vec<String>) {
    let Some(last) = arguments.last().map(|last| last.to_lowercase()) else {
        return;
    };
    let (known, flags): (&[&str], &[&str]) = if is_powershell(arguments) {
        (&["-command", "-c"], &["-Command"])
    } else if is_cmd(arguments) {
        (&["/c"], &["/d", "/c"])
    } else {
        (&["-c"], &["-c"])
    };
    if !known.contains(&&*last) {
        arguments.extend(flags.iter().copied().map(str::to_owned));
    }
}

/// Splits a line into arguments.
fn split(line: &str, windows: bool) -> Result<Vec<String>, ShellError> {
    let mut arguments = Vec::new();
    let mut letters = line.chars().peekable();
    loop {
        while letters.next_if(char::is_ascii_whitespace).is_some() {}
        if letters.peek().is_none() {
            return Ok(arguments);
        }
        let mut argument = String::new();
        while let Some(letter) = letters.next_if(|letter| !letter.is_ascii_whitespace()) {
            match letter {
                // A path of Windows can have a single quotation mark in it.
                '"' | '\'' if letter == '"' || !windows => {
                    let mut closed = false;
                    while let Some(inner) = letters.next() {
                        if inner == letter {
                            closed = true;
                            break;
                        }
                        let escapes = !windows && letter == '"' && inner == '\\';
                        match letters.next_if(|next| escapes && matches!(next, '"' | '\\')) {
                            Some(next) => argument.push(next),
                            None => argument.push(inner),
                        }
                    }
                    if !closed {
                        let text = "shell override has a quotation mark without an end";
                        return Err(ShellError::Execution(text.to_owned()));
                    }
                }
                '\\' if !windows => argument.extend(letters.next()),
                _ => argument.push(letter),
            }
        }
        arguments.push(argument);
    }
}
