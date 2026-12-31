//! Finds programs without a look into the working directory.
//!
//! A file in the working directory can come from anybody, for example from a repository that the agent works on. So a short name such as
//! `docker` or `./docker` never decides which program runs.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::ShellError;
use super::host::{Host, Variables};

/// Tells `cmd.exe` not to look into the working directory first.
const NO_CURRENT_DIRECTORY: &str = "NoDefaultCurrentDirectoryInExePath";

/// Whether a path of Windows names one place, whatever the working directory and the drive are.
fn is_full_windows_path(path: &str) -> bool {
    let is_separator = |letter: u8| matches!(letter, b'\\' | b'/');
    match path.as_bytes() {
        // A share or a device, such as `\\server\share`.
        [one, two, rest @ ..] if is_separator(*one) && is_separator(*two) => !rest.is_empty(),
        [drive, b':', separator, ..] => drive.is_ascii_alphabetic() && is_separator(*separator),
        _ => false,
    }
}

/// The last part of a path. On Windows both separators count.
fn file_name(path: &str, windows: bool) -> &str {
    let name = if windows {
        path.rsplit(['\\', '/', ':']).next()
    } else {
        path.rsplit('/').next()
    };
    name.unwrap_or(path)
}

/// The ending of a file name with its dot. A name that starts with a dot has none.
fn extension(name: &str) -> &str {
    let stem = name.trim_start_matches('.');
    stem.rfind('.')
        .and_then(|dot| stem.get(dot..))
        .unwrap_or_default()
}

/// The entries of `PATH` on Windows can have quotation marks.
fn without_quotes(entry: &str) -> &str {
    entry.trim().trim_matches('"')
}

/// Finds a program by its short name in the full paths of `PATH`. Empty and relative entries are left out.
///
/// On Windows it finds only `.exe` files. The result says that the file is there, and not that you can trust it.
#[must_use]
pub fn find_executable(name: &str, host: &dyn Host) -> Option<String> {
    let search = host.variable("PATH").unwrap_or_default();
    if !host.is_windows() {
        let entries = search.split(':').filter(|entry| entry.starts_with('/'));
        let mut paths = entries.map(|entry| format!("{}/{name}", entry.trim_end_matches('/')));
        return paths.find(|path| host.is_program(path));
    }
    let name = match extension(name) {
        "" => format!("{name}.exe"),
        ending if ending.eq_ignore_ascii_case(".exe") => name.to_owned(),
        _ => return None,
    };
    let entries = search.split(';').map(without_quotes);
    let mut paths = entries
        .filter(|entry| is_full_windows_path(entry))
        .map(|entry| {
            let separator = if entry.ends_with(['\\', '/']) {
                ""
            } else {
                r"\"
            };
            format!("{entry}{separator}{name}")
        });
    paths.find(|path| host.is_file(path))
}

/// Checks that a value of the program names one file. On Windows it also needs its ending, because `C:\docker` can start `C:\docker.exe`.
///
/// It does not look for the file. A missing file fails when it starts.
///
/// # Errors
///
/// The path is relative or short, or it has no ending on Windows. `source` says in the text where the value came from.
pub fn require_full_path(value: &str, source: &str, host: &dyn Host) -> Result<(), ShellError> {
    if host.is_windows() {
        // Windows drops a dot at the end, so `tool.` has no ending.
        let has_ending = extension(file_name(value, true)).len() > 1;
        if is_full_windows_path(value) && has_ending {
            return Ok(());
        }
        return Err(ShellError::Options(format!(
            "{source} must be a full path to the executable including its extension, for example \
             'C:\\Program Files\\PowerShell\\7\\pwsh.exe'; got '{value}'."
        )));
    }
    if value.starts_with('/') {
        return Ok(());
    }
    Err(ShellError::Options(format!(
        "{source} must be a full path to the executable, for example '/usr/bin/zsh'; got '{value}'."
    )))
}

/// The variables for a new shell. Its `PATH` keeps only full paths, so the shell never looks for a program in the working directory.
///
/// # Errors
///
/// On Linux and macOS no full path is left in `PATH`. A shell looks into the working directory when `PATH` is empty.
pub fn restrict_executable_search(
    mut variables: Variables,
    host: &dyn Host,
) -> Result<Variables, ShellError> {
    if host.is_windows() {
        for (name, value) in &mut variables {
            if name.eq_ignore_ascii_case("PATH") {
                let entries = value.to_string_lossy();
                let entries = entries.split(';');
                let kept = entries.filter(|entry| is_full_windows_path(without_quotes(entry)));
                *value = kept.collect::<Vec<_>>().join(";").into();
            }
        }
        variables.insert(NO_CURRENT_DIRECTORY.into(), "1".into());
        return Ok(variables);
    }
    let search = variables.remove(OsStr::new("PATH")).unwrap_or_default();
    let entries = std::env::split_paths(&search);
    let kept: Vec<_> = entries
        .filter(|entry| entry.as_os_str().as_encoded_bytes().starts_with(b"/"))
        .collect();
    let kept: OsString = std::env::join_paths(kept).unwrap_or_default();
    if kept.is_empty() {
        return Err(ShellError::Options(
            "The shell's PATH must contain at least one full directory path, such as '/usr/bin'. \
             Empty and relative PATH entries are removed, and an empty or missing PATH would search \
             the current directory. Set PATH in env (required when clean_env is set, or when inherit does not name it)."
                .to_owned(),
        ));
    }
    variables.insert("PATH".into(), kept);
    Ok(variables)
}

/// The name of a program without its folder and without `.exe`, in small letters.
pub(super) fn program_name(path: &str) -> String {
    let name = Path::new(path).file_name().and_then(OsStr::to_str);
    // A path of Windows is only one name for the other systems.
    let name = file_name(name.unwrap_or(path), true).to_lowercase();
    name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name)
}
