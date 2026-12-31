//! Finds the Claude Code program.

use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind, Result};

const NAME: &str = if cfg!(windows) {
    "claude.exe"
} else {
    "claude"
};

/// Where the ways to install Claude Code put it, below the home folder.
const HOME_FOLDERS: [&str; 5] = [
    ".npm-global/bin",
    ".local/bin",
    "node_modules/.bin",
    ".yarn/bin",
    ".claude/local",
];

/// The first `claude` in `PATH`, or in a usual folder.
pub(super) fn find() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::home_dir();
    let usual = HOME_FOLDERS
        .iter()
        .filter_map(|folder| Some(home.as_ref()?.join(folder)));
    std::env::split_paths(&path)
        // An empty part is the current folder. A program from there is not the one that the person installed.
        .filter(|folder| folder.is_absolute())
        .chain([PathBuf::from("/usr/local/bin")])
        .chain(usual)
        .map(|folder| folder.join(NAME))
        .find(|file| is_program(file))
        .ok_or_else(|| {
            let text = "Claude Code not found. Install it, for example with `npm install -g @anthropic-ai/claude-code`, or give its place in `cli_path`.";
            Error::new(ErrorKind::Agent, text)
        })
}

#[cfg(unix)]
fn is_program(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    file.metadata()
        .is_ok_and(|facts| facts.is_file() && facts.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(file: &Path) -> bool {
    file.is_file()
}
