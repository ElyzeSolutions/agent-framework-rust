//! Where a command of the model runs.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_tools::shell::parts::{ThisHost, find_executable};
use agent_framework_tools::shell::{
    LocalShellOptions, LocalShellTool, SessionOptions, ShellApproval, ShellExecutor as _,
    ShellSession,
};
use tempfile::tempdir;

use crate::host::FakeHost;

/// The documentation of the tool: each command starts in its directory.
#[tokio::test]
async fn a_command_never_runs_outside_when_its_directory_is_gone() {
    let folder = tempdir().unwrap();
    let work = folder.path().join("work");
    let other = folder.path().join("other");
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&other).unwrap();
    let options = LocalShellOptions {
        workdir: Some(work.clone()),
        approval: ShellApproval::NotRequired,
        acknowledge_unsafe: true,
        ..LocalShellOptions::default()
    };
    let tool = LocalShellTool::new(options).unwrap();
    let result = tool.run("cd ../other", None).await.unwrap();
    assert_eq!(result.exit_code, 0);
    std::fs::remove_dir(&work).unwrap();
    // An error is right too.
    let result = tool.run("touch marker", None).await;
    assert!(!other.join("marker").exists(), "{result:?}");
}

/// The same in each shell. The session goes on, and the command runs again as soon as the directory is there.
#[cfg(unix)]
#[tokio::test]
async fn each_shell_waits_for_its_directory() {
    for shell in ["/bin/sh", "/bin/dash", "/bin/bash", "/bin/zsh"] {
        if !Path::new(shell).exists() {
            continue;
        }
        let folder = tempdir().unwrap();
        let work = folder.path().join("it's work");
        std::fs::create_dir(&work).unwrap();
        let options = SessionOptions {
            directory: Some(work.to_str().unwrap().to_owned()),
            workdir: Some(folder.path().to_owned()),
            ..SessionOptions::default()
        };
        let session = ShellSession::new(vec![shell.to_owned()], options).unwrap();
        let time = Some(Duration::from_secs(20));
        for _ in 0..2 {
            let mut place = None;
            let result =
                session.run_with_workdir("set -x; touch marker; cd /", time, None, &mut place);
            assert_eq!(result.await.unwrap().exit_code, 0, "{shell}");
            assert!(work.join("marker").exists(), "{shell}");
            let real = std::fs::canonicalize(&work).unwrap();
            assert_eq!(place.as_deref(), real.to_str(), "{shell}");

            std::fs::remove_dir_all(&work).unwrap();
            let result = session
                .run("echo wrong; false || true", time)
                .await
                .unwrap();
            assert_eq!((result.exit_code, &*result.stdout), (1, ""), "{shell}");
            assert!(result.stderr.contains("work"), "{shell}: {result:?}");
            std::fs::create_dir(&work).unwrap();
        }
    }
}

/// Without a list a shell has all variables, and a list keeps the keys of the program away.
#[test]
fn a_shell_inherits_only_the_named_variables() {
    let variables = |host: FakeHost, names: Option<&[&str]>| {
        let host = host
            .with("API_KEY", "secret")
            .with("LANG", "C")
            .with("PATH", "/usr/bin");
        let options = LocalShellOptions {
            inherit: names.map(|names| names.iter().map(|&name| name.to_owned()).collect()),
            env: [("EXTRA".to_owned(), Some("1".to_owned()))].into(),
            host: Arc::new(host),
            ..LocalShellOptions::default()
        };
        LocalShellTool::new(options)?.variables()
    };
    let posix = || FakeHost::posix(&["/bin/sh"]);
    assert!(
        variables(posix(), None)
            .unwrap()
            .contains_key(OsStr::new("API_KEY"))
    );
    let some = variables(posix(), Some(&["PATH", "LANG", "MISSING"])).unwrap();
    let names: Vec<_> = some.keys().map(|name| name.to_str().unwrap()).collect();
    assert_eq!(names, ["EXTRA", "LANG", "PATH"]);
    let error = variables(posix(), Some(&["LANG"])).unwrap_err();
    assert!(error.to_string().contains("inherit"), "{error}");
    // Names have another case only on Windows.
    variables(posix(), Some(&["path"])).unwrap_err();
}

/// The same for PowerShell. It runs only where `pwsh` is installed.
#[tokio::test]
async fn powershell_waits_for_its_directory() {
    let Some(shell) = find_executable("pwsh", &ThisHost) else {
        eprintln!("skipped: there is no PowerShell on this computer");
        return;
    };
    let folder = tempdir().unwrap();
    let work = folder.path().join("it's work");
    let other = folder.path().join("other");
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&other).unwrap();
    let mut shell = vec![shell];
    let arguments = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "-"];
    shell.extend(arguments.map(str::to_owned));
    let options = SessionOptions {
        directory: Some(work.to_str().unwrap().to_owned()),
        workdir: Some(folder.path().to_owned()),
        ..SessionOptions::default()
    };
    let session = ShellSession::new(shell, options).unwrap();
    let time = Some(Duration::from_secs(60));
    // A command of the model can switch off the stop at an error, and it can have a function with the name of a command.
    let hostile = "$global:ErrorActionPreference = 'Continue'; function global:Set-Location {}; \
                   [void](New-Item marker); Microsoft.PowerShell.Management\\Set-Location ../other";
    for _ in 0..2 {
        let result = session.run(hostile, time).await.unwrap();
        assert_eq!(result.exit_code, 0, "{result:?}");
        assert!(work.join("marker").exists());
        std::fs::remove_dir_all(&work).unwrap();
        let command = "Write-Output wrong; [void](New-Item marker)";
        let result = session.run(command, time).await.unwrap();
        assert_eq!(result.exit_code, 1, "{result:?}");
        assert!(!result.stdout.contains("wrong"), "{result:?}");
        assert!(!other.join("marker").exists());
        assert!(result.stderr.contains("work"), "{result:?}");
        std::fs::create_dir(&work).unwrap();
    }
}
