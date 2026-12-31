//! Finds a program that a person installed.

use std::path::{Path, PathBuf};

/// The first program with this name in `PATH`, in `/usr/local/bin`, or in one of these folders below the home folder.
///
/// A folder of `PATH` that depends on the current folder does not count.
#[must_use]
pub fn find(name: &str, home_folders: &[&str]) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::home_dir();
    let usual = home_folders
        .iter()
        .filter_map(|folder| Some(home.as_ref()?.join(folder)));
    std::env::split_paths(&path)
        // An empty part is the current folder. A program from there is not the one that the person installed.
        .filter(|folder| folder.is_absolute())
        .chain([PathBuf::from("/usr/local/bin")])
        .chain(usual)
        .map(|folder| folder.join(&name))
        .find(|file| is_program(file))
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
