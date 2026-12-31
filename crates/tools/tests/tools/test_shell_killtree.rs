//! Python replaces the calls of the system. These tests look at real processes instead.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use agent_framework_tools::process::{Pipes, Process, taskkill};
use tempfile::tempdir;
use tokio::process::Command;

use crate::processes::{id_in, is_alive, until};

const WINDOWS: &str = r"C:\Windows\System32\taskkill.exe";

fn start(script: &str, folder: &Path) -> (Process, Pipes) {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]).current_dir(folder);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    Process::start(command).unwrap()
}

#[test]
fn test_resolve_taskkill_uses_systemroot_and_caches() {
    let is_file = |path: &str| path.ends_with("taskkill.exe");
    let path = taskkill::path(Some(r"C:\Windows"), is_file);
    assert_eq!(path.as_deref(), Some(WINDOWS));
    let path = taskkill::path(Some(r"D:\Windows\"), is_file);
    assert_eq!(path.as_deref(), Some(r"D:\Windows\System32\taskkill.exe"));
    // Without the variable the usual folder counts, and never the working directory.
    for missing in [None, Some("")] {
        let path = taskkill::path(missing, is_file);
        assert_eq!(path.as_deref(), Some(WINDOWS));
    }
}

#[test]
fn test_resolve_taskkill_refuses_the_bare_name_when_the_system_binary_is_missing() {
    assert_eq!(taskkill::path(Some(r"C:\Windows"), |_| false), None);
}

#[tokio::test]
async fn test_kill_process_tree_short_circuits_or_delegates() {
    let folder = tempdir().unwrap();
    let (ended, _) = start("exit 3", folder.path());
    assert_eq!(ended.wait().await, 3);
    let started = Instant::now();
    ended.kill(Duration::from_secs(5)).await;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(ended.exit_code(), Some(3));

    let (live, _) = start("exec sleep 30", folder.path());
    live.kill(Duration::from_secs(5)).await;
    assert_eq!(live.exit_code(), Some(-15));
}

#[tokio::test]
async fn test_kill_via_psutil_terminates_parent_and_children() {
    let folder = tempdir().unwrap();
    // Both ignore the polite request, so both must be ended by force.
    let script =
        "trap '' TERM; sh -c 'echo $$ > child; for i in $(seq 200); do sleep 0.05; done'; sleep 30";
    let (process, _) = start(script, folder.path());
    let child = id_in(&folder.path().join("child")).await;
    process.kill(Duration::from_millis(300)).await;
    assert_eq!(process.exit_code(), Some(-9));
    until("end of the child", || !is_alive(child)).await;
}

#[tokio::test]
async fn test_kill_via_psutil_handles_missing_parent_process() {
    let folder = tempdir().unwrap();
    let (process, _) = start("exit 0", folder.path());
    until("end", || process.exit_code().is_some()).await;
    // Several calls after the end are fine too.
    process.kill(Duration::from_millis(10)).await;
    process.kill(Duration::from_millis(10)).await;
    process.kill_now();
    assert_eq!(process.exit_code(), Some(0));
}

#[tokio::test]
async fn test_kill_via_stdlib_posix_escalates_to_sigkill() {
    let folder = tempdir().unwrap();
    let script =
        "trap 'echo 1 > asked' TERM; echo 1 > ready; for i in $(seq 200); do sleep 0.05; done";
    let (process, _) = start(script, folder.path());
    id_in(&folder.path().join("ready")).await;
    process.kill(Duration::from_millis(500)).await;
    assert_eq!(id_in(&folder.path().join("asked")).await, 1);
    assert_eq!(process.exit_code(), Some(-9));
}

#[tokio::test]
async fn test_kill_via_psutil_signals_process_group_after_shell_exited() {
    let folder = tempdir().unwrap();
    let script = "sleep 30 & echo $! > polite; \
                  sh -c 'trap \"\" TERM; echo $$ > stubborn; for i in $(seq 200); do sleep 0.05; done' & exit 0";
    let (process, _) = start(script, folder.path());
    assert_eq!(process.wait().await, 0);
    let polite = id_in(&folder.path().join("polite")).await;
    let stubborn = id_in(&folder.path().join("stubborn")).await;
    assert!(is_alive(polite) && is_alive(stubborn));
    process.kill(Duration::from_millis(300)).await;
    until("end of the group", || {
        !is_alive(polite) && !is_alive(stubborn)
    })
    .await;
}
