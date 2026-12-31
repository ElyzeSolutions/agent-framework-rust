use super::*;

const VARIABLE: &str = "AGENT_FRAMEWORK_SHELL";

fn is_empty_error(shell: &ShellCommand, input: Input) -> bool {
    let error = resolve_shell(Some(shell), input, &FakeHost::default()).unwrap_err();
    matches!(&error, ShellError::Execution(text) if text.contains("must not be empty"))
}

#[test]
fn test_empty_string_shell_override_rejected() {
    assert!(is_empty_error(&"".into(), Input::Session));
}

#[test]
fn test_whitespace_string_shell_override_rejected() {
    assert!(is_empty_error(&"   ".into(), Input::Argument));
}

#[test]
fn test_empty_sequence_shell_override_rejected() {
    assert!(is_empty_error(&Vec::new().into(), Input::Session));
}

#[test]
fn test_resolve_shell_prefers_environment_override() {
    let host = FakeHost::posix(&["/bin/bash"]).with(VARIABLE, "/custom/pwsh -NoProfile");
    let shell = resolve_shell(None, Input::Argument, &host).unwrap();
    assert_eq!(shell, ["/custom/pwsh", "-NoProfile", "-Command"]);
}

fn assert_no_full_path(shell: Option<&ShellCommand>, host: &FakeHost, source: &str) {
    let error = resolve_shell(shell, Input::Session, host).unwrap_err();
    let expected = format!("{source} must be a full path");
    assert!(
        matches!(&error, ShellError::Execution(text) if text.starts_with(&expected)),
        "{error}"
    );
}

#[test]
fn test_resolve_shell_windows_rejects_overrides_that_are_not_full_paths_with_an_extension() {
    let installed = format!(r"{POWERSHELL_7}\pwsh.exe");
    // The file is in every place, so only the form of the path decides.
    let files = [&*installed, r".\pwsh.exe", "pwsh.exe"];
    let host = FakeHost::windows(&format!(".;{POWERSHELL_7}"), &files);
    let without_extension = format!(r"{POWERSHELL_7}\pwsh");
    let shells = [
        "pwsh",
        "pwsh.exe",
        r".\pwsh.exe",
        r"bin\pwsh.exe",
        "C:pwsh.exe",
        r"\pwsh.exe",
        &without_extension,
        "/opt/pwsh",
    ];
    for shell in shells {
        assert_no_full_path(Some(&shell.into()), &host, "shell");
        assert_no_full_path(
            Some(&strings(&[shell, "-NoProfile"]).into()),
            &host,
            "shell",
        );
        assert_no_full_path(None, &host.clone().with(VARIABLE, shell), VARIABLE);
    }
}

#[test]
fn test_resolve_shell_posix_rejects_overrides_that_are_not_full_paths() {
    for shell in ["zsh", "bin/zsh", "./zsh", "../zsh"] {
        assert_no_full_path(Some(&shell.into()), &FakeHost::default(), "shell");
        let host = FakeHost::default().with(VARIABLE, &format!("{shell} -l"));
        assert_no_full_path(None, &host, VARIABLE);
    }
}

#[test]
fn test_resolve_shell_windows_keeps_full_paths() {
    let program = format!(r"{POWERSHELL_7}\pwsh.exe");
    for shell in [
        strings(&[&program, "-NoProfile"]),
        strings(&[r"\\server\share\pwsh.exe"]),
    ] {
        let host = FakeHost::windows(TRUSTED, &[]);
        let resolved = resolve_shell(Some(&shell.clone().into()), Input::Session, &host);
        assert_eq!(resolved.unwrap(), shell);
    }
}

#[test]
fn test_resolve_shell_windows_keeps_backslashes_in_string_overrides() {
    let program = format!(r"{POWERSHELL_7}\pwsh.exe");
    let quoted = format!(r#""{program}" -NoLogo"#);
    let cases = [
        (r"C:\Tools\pwsh.exe -NoLogo", r"C:\Tools\pwsh.exe"),
        (&quoted, &program),
    ];
    let host = FakeHost::windows(TRUSTED, &[]);
    for (line, program) in cases {
        let expected = [program, "-NoLogo"];
        assert_eq!(chosen(line, Input::Session, &host).unwrap(), expected);
        let host = host.clone().with(VARIABLE, line);
        assert_eq!(
            resolve_shell(None, Input::Session, &host).unwrap(),
            expected
        );
    }
}
