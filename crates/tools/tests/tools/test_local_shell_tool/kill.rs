use std::time::Instant;

use tempfile::tempdir;

use super::capture::DETACHED;
use super::*;
use crate::processes::{id_in, is_alive, until};

fn with_time(milliseconds: u64, folder: &Path) -> Arc<LocalShellTool> {
    tool(LocalShellOptions {
        timeout: Some(Duration::from_millis(milliseconds)),
        workdir: Some(folder.to_owned()),
        shell: Some(strings(&["/bin/bash"]).into()),
        ..stateless()
    })
}

#[tokio::test]
async fn test_stateless_timeout_kills_long_command() {
    let folder = tempdir().unwrap();
    let result = run(&with_time(300, folder.path()), "sleep 30").await;
    assert!(result.timed_out);
    assert!(result.duration < Duration::from_secs(5));
}

#[tokio::test]
async fn test_stateless_timeout_kills_background_jobs_holding_pipes() {
    for command in [
        "sleep 30 & echo $! > job",
        "(sleep 30 & echo $! > job); sleep 30",
    ] {
        let folder = tempdir().unwrap();
        let started = Instant::now();
        let result = run(&with_time(500, folder.path()), command).await;
        assert!(result.timed_out);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!is_alive(id_in(&folder.path().join("job")).await));
    }
}

#[tokio::test]
async fn test_stateless_timeout_closes_pipes_held_by_detached_child() {
    let folder = tempdir().unwrap();
    // Nothing connects the job with the command any more: it has a group of its own, and its parent ended.
    std::fs::write(folder.path().join("leave.sh"), DETACHED).unwrap();
    let command = "bash ./leave.sh; sleep 30";
    let result = run(&with_time(500, folder.path()), command).await;
    assert!(result.timed_out);
    let detached = id_in(&folder.path().join("detached")).await;
    until("closed pipe", || folder.path().join("closed").exists()).await;
    let mut end = std::process::Command::new("kill");
    assert!(end.arg(detached.to_string()).status().unwrap().success());
}

/// In a small container nobody collects ended processes.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_stateless_timeout_does_not_wait_for_unreaped_zombies() {
    use rustix::process::{getpid, set_child_subreaper};

    let folder = tempdir().unwrap();
    // Orphans come to this process, and it never looks at them.
    set_child_subreaper(Some(getpid())).unwrap();
    let started = Instant::now();
    let result = run(&with_time(500, folder.path()), "sleep 30 & sleep 30").await;
    let time = started.elapsed();
    set_child_subreaper(None).unwrap();
    assert!(result.timed_out);
    assert!(time < Duration::from_secs(2));
}
