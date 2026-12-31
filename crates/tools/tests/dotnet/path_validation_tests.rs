//! `PathValidationTests`: which paths and which entries of `PATH` a program may come from.
//!
//! The computers are not real, so the rules of Windows are tested on each system.

use std::fs;
use std::path::Path;

use agent_framework_tools::code_act::CodeActError;
use agent_framework_tools::code_act::parts::check_python;
use agent_framework_tools::shell::ShellError;
use agent_framework_tools::shell::parts::{
    Host, ThisHost, find_executable, require_full_path, restrict_executable_search,
};

use crate::host::FakeHost;

/// A computer with a file, on Linux and on Windows.
fn posix() -> FakeHost {
    FakeHost::posix(&["/tmp/tool"])
}

fn windows() -> FakeHost {
    FakeHost::windows("", &[r"C:\tools\tool.exe", r"C:\tools\tool"])
}

fn check(path: &str, host: &dyn Host) -> Result<(), ShellError> {
    require_full_path(path, "toolPath", host)
}

/// The text of the error, which must name the setting.
fn refused(path: &str, host: &dyn Host) -> String {
    let text = check(path, host).unwrap_err().to_string();
    assert!(text.contains("toolPath"), "{text}");
    text
}

const PARTIAL: [&str; 10] = [
    "",
    "   ",
    "docker",
    "docker.exe",
    "./docker",
    "../docker",
    r".\docker.exe",
    r"..\docker.exe",
    "C:docker.exe",
    r"\docker.exe",
];

#[test]
fn is_fully_qualified_path_returns_false_for_partial_paths() {
    for path in PARTIAL {
        refused(path, &posix());
        refused(path, &windows());
    }
}

#[test]
fn is_fully_qualified_path_returns_true_for_windows_full_paths() {
    for path in [
        r"C:\tools\docker.exe",
        "C:/tools/docker.exe",
        r"c:\tools\docker.exe",
        r"\\server\share\docker.exe",
        r"\\?\C:\tools\docker.exe",
        r"\\.\C:\tools\docker.exe",
    ] {
        check(path, &windows()).unwrap();
    }
}

#[test]
fn is_fully_qualified_path_rooted_unix_path_is_full_only_off_windows() {
    for path in ["/usr/bin/docker", "/"] {
        check(path, &posix()).unwrap();
        refused(path, &windows());
    }
}

#[test]
fn is_fully_qualified_path_returns_true_for_temp_path() {
    let path = std::env::temp_dir().join("tool.exe");
    check(path.to_str().unwrap(), &ThisHost).unwrap();
}

#[test]
fn validate_fully_qualified_path_partial_path_throws_argument_exception() {
    for path in ["", "   ", "docker", "./docker"] {
        let text = refused(path, &posix());
        assert!(text.contains("must be a full path"), "{text}");
    }
}

/// The check looks at the text only.
#[test]
fn validate_fully_qualified_path_missing_full_path_does_not_throw() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("missing").join("tool.exe");
    check(path.to_str().unwrap(), &ThisHost).unwrap();
}

#[test]
fn validate_fully_qualified_executable_path_no_extension_throws_on_windows_only() {
    let text = refused(r"C:\tools\tool", &windows());
    assert!(text.contains("including its extension"), "{text}");
    check("/tmp/tool", &posix()).unwrap();
}

#[test]
fn validate_fully_qualified_executable_path_trailing_dot_throws_on_windows() {
    refused(r"C:\tools\tool.", &windows());
}

#[test]
fn validate_fully_qualified_executable_path_with_extension_does_not_throw() {
    check(r"C:\tools\tool.exe", &windows()).unwrap();
    check("/tmp/tool.exe", &posix()).unwrap();
}

/// The check of a file that must be there already. The interpreter of Python has it.
fn check_file(path: &str, host: &dyn Host) -> Result<(), CodeActError> {
    check_python(Path::new(path), host)
}

#[test]
fn validate_fully_qualified_path_to_existing_executable_partial_path_throws_argument_exception() {
    let error = check_file("docker", &posix()).unwrap_err();
    assert!(matches!(error, CodeActError::Options(_)), "{error}");
    assert!(error.to_string().contains("must be a full path"), "{error}");
}

/// Windows would start `tool.exe` in place of the file that was checked.
#[test]
fn validate_fully_qualified_path_to_existing_executable_existing_file_without_extension_throws_on_windows()
 {
    assert!(windows().is_file(r"C:\tools\tool"));
    let error = check_file(r"C:\tools\tool", &windows()).unwrap_err();
    assert!(matches!(error, CodeActError::Options(_)), "{error}");
}

fn assert_missing(path: &Path) {
    match check_python(path, &ThisHost).unwrap_err() {
        CodeActError::MissingPython(missing) => assert_eq!(missing, path),
        error => panic!("{error}"),
    }
}

#[test]
fn validate_fully_qualified_path_to_existing_executable_missing_file_throws_file_not_found_exception()
 {
    let folder = tempfile::tempdir().unwrap();
    assert_missing(&folder.path().join("tool.exe"));
}

#[test]
fn validate_fully_qualified_path_to_existing_executable_directory_throws_file_not_found_exception()
{
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("tool.exe");
    fs::create_dir(&path).unwrap();
    assert_missing(&path);
}

#[test]
fn validate_fully_qualified_path_to_existing_executable_existing_file_does_not_throw() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("tool.exe");
    fs::write(&path, "").unwrap();
    check_python(&path, &ThisHost).unwrap();
}

/// A file in the working directory is never found, also when `PATH` names this directory.
#[test]
fn try_find_on_path_skips_relative_entries() {
    let files = [
        "planted/tool",
        "./tool",
        "/tool",
        "tool",
        "/opt/trusted/tool",
    ];
    let host = FakeHost::posix(&files).with("PATH", "planted:.::/opt/trusted");
    let found = find_executable("tool", &host);
    assert_eq!(found.as_deref(), Some("/opt/trusted/tool"));
    let relative = FakeHost::posix(&files).with("PATH", "planted:.:");
    assert_eq!(find_executable("tool", &relative), None);

    let files = [
        r"planted\tool.exe",
        r".\tool.exe",
        "tool.exe",
        r"C:\trusted\tool.exe",
    ];
    let host = FakeHost::windows(r"planted;.;;C:\trusted", &files);
    let found = find_executable("tool.exe", &host);
    assert_eq!(found.as_deref(), Some(r"C:\trusted\tool.exe"));
    let relative = FakeHost::windows("planted;.;", &files);
    assert_eq!(find_executable("tool.exe", &relative), None);
}

#[test]
fn try_find_on_path_empty_path_returns_false() {
    let files = ["tool", "/tool"];
    assert_eq!(find_executable("tool", &FakeHost::posix(&files)), None);
    let empty = FakeHost::posix(&files).with("PATH", "");
    assert_eq!(find_executable("tool", &empty), None);
}

/// The `PATH` that a new shell gets.
fn path_of_shell(path: &str, host: FakeHost) -> Result<String, ShellError> {
    let host = host.with("PATH", path);
    let variables = restrict_executable_search(host.variables(), &host)?;
    let path = &variables[std::ffi::OsStr::new("PATH")];
    Ok(path.to_str().unwrap().to_owned())
}

#[test]
fn remove_relative_path_entries_keeps_only_full_paths_in_order() {
    let path = path_of_shell(".:/tmp/first::relative:../up:/tmp/second: ", posix());
    assert_eq!(path.unwrap(), "/tmp/first:/tmp/second");
    let path = path_of_shell(r".;C:\first;;relative;..\up;D:\second; ", windows());
    assert_eq!(path.unwrap(), r"C:\first;D:\second");
}

/// On Linux and macOS this is an error, as in Python: a shell with an empty `PATH` looks into the working directory.
#[test]
fn remove_relative_path_entries_no_full_paths_returns_empty() {
    for path in ["", "."] {
        assert_eq!(path_of_shell(path, windows()).unwrap(), "");
        let error = path_of_shell(path, posix()).unwrap_err();
        assert!(matches!(error, ShellError::Options(_)), "{error}");
    }
}
