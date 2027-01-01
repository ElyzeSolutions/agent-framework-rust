//! What a session writes into its shell.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::shell::quote::{quote_posix, quote_powershell};

/// The language of a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Dialect {
    /// A shell such as `sh`, `bash` or `dash`.
    Posix,
    /// A POSIX shell with differences of its own.
    Zsh,
    /// PowerShell.
    PowerShell,
}

/// The line that runs a command and then writes the marker, `_` and the exit code.
///
/// The command starts in `directory`, or without one where the shell is. When the shell cannot go to the directory, the command does not run
/// and the exit code is 1: a command that deletes files must not run in another place. The Python version runs it where the shell is.
#[must_use]
pub fn command_script(
    dialect: Dialect,
    directory: Option<&str>,
    command: &str,
    marker: &str,
) -> String {
    match dialect {
        Dialect::PowerShell => powershell(directory, command, marker),
        Dialect::Zsh => posix(directory, command, marker, true),
        Dialect::Posix => posix(directory, command, marker, false),
    }
}

/// The command is one quoted word for `eval`, so a mistake in it cannot reach the lines behind it.
///
/// - `eval` runs in this shell, so a new directory, variables and functions stay for the next command.
/// - `command eval` does not call a function with the name `eval`, and in `dash` a wrong syntax does not end the shell. The `\` stops an
///   alias with the name `command`.
/// - `set -x` is off around the call, because it would write the text of the command. The start of the text switches it on again.
/// - A function with the name `command` can take the call away. Then `__af_xr` is not set, although the exit code is 0. The script says so
///   and removes the function.
/// - It uses only parts of the shell itself, so it also works when the system starts no more processes.
fn posix(directory: Option<&str>, command: &str, marker: &str, zsh: bool) -> String {
    let text = format!("__af_xr=1; case $__af_e in *x*) set -x;; esac; {command}");
    let call = if zsh {
        // Only with this option `command eval` finds the `eval` of the shell. The command itself runs with the option as it was.
        let text = quote_posix(&format!(
            r#"case "$__af_restore_pb" in 1) set +o POSIX_BUILTINS;; esac; {text}"#
        ));
        format!(
            " __af_restore_pb=; if ! [[ -o POSIX_BUILTINS ]]; then set -o POSIX_BUILTINS; __af_restore_pb=1; fi; \
             \\command eval {text}; __af_rc=$?; \
             case \"${{__af_xr:-n}}$__af_restore_pb\" in n1) set +o POSIX_BUILTINS;; esac;"
        )
    } else {
        format!(" \\command eval {}; __af_rc=$?;", quote_posix(&text))
    };
    let call = match directory {
        // In zsh `command cd` starts a program, and that cannot change the directory of the shell.
        Some(path) => {
            let builtin = if zsh { "builtin" } else { "command" };
            let path = quote_posix(path);
            format!(" if \\{builtin} cd -- {path}; then{call} else __af_rc=1; fi;")
        }
        None => call,
    };
    format!(
        "__af_e=$-; set +ex; __af_xr=;{call} \
         case \"${{__af_xr:-n}}$__af_rc\" in n0) unset -f command; __af_rc=1; \
         printf '%s\\n' 'agent-framework: removed shell function \"command\" \
         because it prevented the builtin command from running' >&2;; esac; \
         case \"${{__af_xr:-n}}$__af_e\" in n*x*) set -x;; esac; \
         case \"$__af_e\" in *e*) set -e;; esac; \
         printf '\\n{marker}_%s\\n' \"$__af_rc\"\n"
    )
}

/// PowerShell waits for more lines when a block is not complete, so the command comes as Base64 in one line.
///
/// - The `.` runs the block in the session itself, so variables and functions stay for the next command. In Python they go away with it.
/// - `$LASTEXITCODE` stays from an earlier command. Each program sets a new object, so another object says that this command set it.
/// - `Out-Default` writes tables before the marker. Without it PowerShell writes them after the whole block.
fn powershell(directory: Option<&str>, command: &str, marker: &str) -> String {
    let go = directory.map_or_else(String::new, |path| {
        let path = quote_powershell(path);
        format!(
            "Microsoft.PowerShell.Management\\Set-Location -LiteralPath {path} -ErrorAction Stop; "
        )
    });
    let encoded = STANDARD.encode(command);
    format!(
        ". {{ $__af_rc = 0; $__af_last = $LASTEXITCODE; try {{ {go}\
         $__af_cmd = [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{encoded}')); \
         Invoke-Expression $__af_cmd | Out-Default; $__af_ok = $?; \
         if (-not [object]::ReferenceEquals($LASTEXITCODE, $__af_last)) {{ $__af_rc = $LASTEXITCODE }} \
         elseif (-not $__af_ok) {{ $__af_rc = 1 }} \
         }} catch {{ [Console]::Error.WriteLine($_.ToString()); $__af_rc = 1 }} \
         finally {{ [Console]::WriteLine('{marker}_' + $__af_rc); [Console]::Out.Flush() }} }}\n"
    )
}

/// The line that finds out whether a POSIX shell is zsh. The exit code is 1 for zsh, 0 for another shell and 2 when the shell cannot tell.
///
/// Only zsh knows `${+name}`; a variable such as `ZSH_VERSION` can come from somewhere else. The second part starts a process of its own,
/// so a system without free processes does not look like another shell.
#[must_use]
pub(super) fn dialect_script(marker: &str) -> String {
    format!(
        "if ( __af_zsh=${{+ZSH_VERSION}}; exit 7 ) 2>/dev/null; then __af_rc=0; else __af_rc=$?; fi; \
         case $__af_rc in 7) __af_rc=1;; \
         *) if ( exit 0 ) 2>/dev/null; then __af_rc=0; else __af_rc=2; fi;; esac; \
         printf '\\n{marker}_%s\\n' \"$__af_rc\"; unset __af_rc\n"
    )
}
