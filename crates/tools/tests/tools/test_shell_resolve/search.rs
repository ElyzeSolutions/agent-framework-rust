#[cfg(unix)]
use agent_framework_tools::shell::parts::Host;

use super::*;

const PLANTED: [&str; 5] = [
    r".\docker.exe",
    r"bin\docker.exe",
    r"C:docker.exe",
    r"C:Tools\docker.exe",
    r"\rooted\docker.exe",
];

fn planted_path() -> String {
    format!(r".;;bin;C:;C:Tools;\rooted;{TRUSTED}")
}

#[test]
fn test_find_executable_searches_only_fully_qualified_path_entries() {
    let trusted = format!(r"{TRUSTED}\docker.exe");
    let files = [&PLANTED[..], &[&trusted]].concat();
    let host = FakeHost::windows(&planted_path(), &files);
    assert_eq!(find_executable("docker", &host), Some(trusted));
}

#[test]
fn test_find_executable_returns_none_when_only_current_directory_dependent_entries_match() {
    let files = [&PLANTED[..], &["docker.exe"]].concat();
    let host = FakeHost::windows(&planted_path(), &files);
    assert_eq!(find_executable("docker", &host), None);
}

#[test]
fn test_find_executable_returns_the_first_match_in_path_order() {
    let files = [r"C:\First\docker.exe", r"C:\Second\docker.exe"];
    let host = FakeHost::windows(r"C:\First;C:\Second", &files);
    assert_eq!(find_executable("docker", &host).unwrap(), files[0]);
}

#[test]
fn test_find_executable_finds_only_exe_files_on_windows() {
    let files = ["exe", "cmd", "bat"].map(|ending| format!(r"{TRUSTED}\pwsh.{ending}"));
    let host = FakeHost::windows(TRUSTED, &files.each_ref().map(String::as_str));
    let found = Some(files[0].clone());
    let cases = [
        ("pwsh", found.clone()),
        ("pwsh.exe", found),
        ("pwsh.cmd", None),
        ("pwsh.bat", None),
    ];
    for (name, expected) in cases {
        assert_eq!(find_executable(name, &host), expected, "{name}");
    }
}

#[test]
fn test_find_executable_accepts_quoted_and_unc_path_entries() {
    let files = [
        r"C:\Program Files\Docker\docker.exe",
        r"\\server\share\bin\podman.exe",
    ];
    let host = FakeHost::windows(r#""C:\Program Files\Docker";\\server\share\bin"#, &files);
    assert_eq!(find_executable("docker", &host).unwrap(), files[0]);
    assert_eq!(find_executable("podman", &host).unwrap(), files[1]);
}

#[test]
fn test_find_executable_accepts_unc_share_roots_without_a_trailing_separator() {
    for entry in [r"\\server\share", "//server/share", r"\\?\UNC\server\share"] {
        let expected = format!(r"{entry}\docker.exe");
        let host = FakeHost::windows(entry, &[&expected]);
        assert_eq!(find_executable("docker", &host), Some(expected));
    }
}

#[test]
fn test_require_full_path_accepts_full_paths_with_an_extension_on_windows() {
    let host = FakeHost::windows(TRUSTED, &[]);
    for path in [
        r"C:\tools\docker.exe",
        r"\\server\share\docker.exe",
        "//server/share/docker.exe",
    ] {
        require_full_path(path, "docker_binary", &host).unwrap();
    }
}

#[test]
fn test_require_full_path_accepts_absolute_paths_on_posix() {
    // The file is not there. That fails when it starts.
    for path in ["/usr/bin/docker", "/usr/local/bin/podman"] {
        require_full_path(path, "docker_binary", &FakeHost::default()).unwrap();
    }
}

/// The real files with the `PATH` of a test.
#[cfg(unix)]
#[derive(Debug)]
struct WithPath(String);

#[cfg(unix)]
impl Host for WithPath {
    fn is_windows(&self) -> bool {
        false
    }

    fn variables(&self) -> Variables {
        variables(&[("PATH", &self.0)])
    }

    fn is_file(&self, path: &str) -> bool {
        ThisHost.is_file(path)
    }

    fn is_program(&self, path: &str) -> bool {
        ThisHost.is_program(path)
    }
}

#[cfg(unix)]
#[test]
fn test_find_executable_skips_empty_and_relative_path_entries_on_posix() {
    // The working directory of a test is the folder of the crate. The planted files are below it, in the target folder.
    let here = std::env::current_dir().unwrap();
    let folder = tempfile::tempdir_in(&here).unwrap();
    let name = "af-planted-git";
    let trusted = folder.path().join("trusted");
    let relative = folder.path().strip_prefix(&here).unwrap().join("bin");
    for place in [&trusted, &here.join(&relative)] {
        std::fs::create_dir(place).unwrap();
        write_program(&place.join(name));
    }
    let path = format!(":.:{}:{}", relative.display(), trusted.display());
    let found = find_executable(name, &WithPath(path)).unwrap();
    assert_eq!(found, trusted.join(name).to_str().unwrap());
}

#[cfg(unix)]
fn write_program(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn test_find_executable_skips_files_that_are_not_executable_on_posix() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("git"), "").unwrap();
    let host = WithPath(folder.path().to_str().unwrap().to_owned());
    assert_eq!(find_executable("git", &host), None);
}

#[test]
fn test_restrict_executable_search_keeps_only_absolute_path_entries_on_posix() {
    let before = variables(&[
        ("PATH", ":.:bin:/usr/bin:../tools:/opt/tools"),
        ("HOME", "/home/user"),
    ]);
    let after = restrict_executable_search(before, &FakeHost::default()).unwrap();
    let expected = variables(&[("PATH", "/usr/bin:/opt/tools"), ("HOME", "/home/user")]);
    assert_eq!(after, expected);
}

#[test]
fn test_restrict_executable_search_cleans_every_path_key_on_windows() {
    let before = variables(&[
        (
            "Path",
            r#".;;bin;C:dir;\dir;C:\Windows;"C:\Program Files\Tools";\\server\share"#,
        ),
        ("PATH", &format!(".;{TRUSTED}")),
        ("OTHER", "1"),
    ]);
    let after = restrict_executable_search(before, &FakeHost::windows(TRUSTED, &[])).unwrap();
    let expected = variables(&[
        (
            "Path",
            r#"C:\Windows;"C:\Program Files\Tools";\\server\share"#,
        ),
        ("PATH", TRUSTED),
        ("OTHER", "1"),
        ("NoDefaultCurrentDirectoryInExePath", "1"),
    ]);
    assert_eq!(after, expected);
}

#[test]
fn test_restrict_executable_search_sets_the_current_directory_switch_only_on_windows() {
    let only_path = variables(&[("PATH", "/usr/bin")]);
    let after = restrict_executable_search(only_path.clone(), &FakeHost::default());
    assert_eq!(after.unwrap(), only_path);

    let after = restrict_executable_search(variables(&[]), &FakeHost::windows(TRUSTED, &[]));
    assert_eq!(
        after.unwrap(),
        variables(&[("NoDefaultCurrentDirectoryInExePath", "1")])
    );
}

#[test]
fn test_restrict_executable_search_rejects_a_path_without_full_directories_on_posix() {
    for before in [variables(&[]), path(""), path("."), path(".:bin:")] {
        let error = restrict_executable_search(before, &FakeHost::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("at least one full directory path")
        );
    }
}

fn path(value: &str) -> Variables {
    variables(&[("PATH", value)])
}

#[test]
fn test_restrict_executable_search_allows_a_path_without_full_directories_on_windows() {
    let after = restrict_executable_search(path(r".;bin"), &FakeHost::windows(TRUSTED, &[]));
    let expected = variables(&[("PATH", ""), ("NoDefaultCurrentDirectoryInExePath", "1")]);
    assert_eq!(after.unwrap(), expected);
}

/// The files are empty, and nobody starts them.
#[cfg(windows)]
#[test]
fn test_windows_lookup_ignores_executables_in_the_current_directory() {
    let folder = tempfile::tempdir().unwrap();
    for name in [
        "pwsh.exe",
        "pwsh.cmd",
        "powershell.exe",
        "powershell.cmd",
        "docker.exe",
    ] {
        std::fs::write(folder.path().join(name), "").unwrap();
    }
    std::env::set_current_dir(folder.path()).unwrap();
    let is_planted = |path: &str| std::path::Path::new(path).parent() == Some(folder.path());
    let shell = resolve_shell(None, Input::Argument, &ThisHost).unwrap();
    assert!(std::path::Path::new(&shell[0]).is_absolute());
    assert!(!is_planted(&shell[0]));
    let docker = find_executable("docker", &ThisHost);
    assert!(!docker.is_some_and(|path| is_planted(&path)));
}
