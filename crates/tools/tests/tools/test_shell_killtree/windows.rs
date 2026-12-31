//! Nobody ran these tests yet: the build machines have no Windows.

use std::process::Stdio;
use std::time::Duration;

use agent_framework_testkit::in_another_process;
use agent_framework_tools::process::{Process, taskkill};
use tokio::process::Command;

#[tokio::test]
async fn test_kill_via_stdlib_windows_uses_taskkill_and_proc_kill() {
    let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
    command.args(["/d", "/c", "ping -n 30 127.0.0.1"]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let (process, _) = Process::start(command).unwrap();
    assert_eq!(process.exit_code(), None);
    process.kill(Duration::from_secs(5)).await;
    assert!(process.exit_code().is_some());
}

/// The variable `SystemRoot` counts for the whole process, so the test runs in one of its own.
#[tokio::test]
async fn test_kill_via_stdlib_windows_does_not_launch_taskkill_when_it_is_missing() {
    let empty = tempfile::tempdir().unwrap();
    let root = empty.path().to_str().unwrap();
    let name = "test_shell_killtree::windows::test_kill_via_stdlib_windows_does_not_launch_taskkill_when_it_is_missing";
    if !in_another_process(name, &[("SystemRoot", root)]) {
        return;
    }
    let root = std::env::var("SystemRoot").unwrap();
    let is_file = |path: &str| std::path::Path::new(path).is_file();
    assert_eq!(taskkill::path(Some(&root), is_file), None);

    // It waits for a command that never comes.
    let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
    command.args(["/d", "/k"]);
    command.stdin(Stdio::piped()).stdout(Stdio::null());
    let (process, _pipes) = Process::start(command).unwrap();
    assert_eq!(process.exit_code(), None);
    process.kill(Duration::from_secs(5)).await;
    assert!(process.exit_code().is_some());
}
