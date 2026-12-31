//! Everything that a command started ends with it.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use agent_framework_tools::process::{GRACE, Process};
use agent_framework_tools::shell::parts::{StatelessOptions, run_stateless};
use tempfile::tempdir;
use tokio::process::Command;

use crate::processes::{id_in, is_alive, until};

/// Three levels, and the last one is in a group of its own as a job of an interactive shell is.
const TREE: &str = "set -m; sh -c 'echo $$ > middle; sh -c \"echo \\$\\$ > last; exec sleep 30\" & \
                    wait' & echo $! > first; wait";

fn start(script: &str, folder: &Path) -> Process {
    let mut command = Command::new("/bin/bash");
    command.args(["-c", script]).current_dir(folder);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    Process::start(command).unwrap().0
}

async fn ids(folder: &Path) -> [u32; 3] {
    let mut ids = [0; 3];
    for (id, name) in ids.iter_mut().zip(["first", "middle", "last"]) {
        *id = id_in(&folder.join(name)).await;
    }
    ids
}

async fn all_end(ids: [u32; 3]) {
    until("end of the tree", || ids.iter().all(|id| !is_alive(*id))).await;
}

#[tokio::test]
async fn a_dropped_process_takes_other_groups_with_it() {
    let folder = tempdir().unwrap();
    let process = start(TREE, folder.path());
    let ids = ids(folder.path()).await;
    assert!(ids.iter().all(|id| is_alive(*id)));
    drop(process);
    all_end(ids).await;
}

#[tokio::test]
async fn a_dropped_kill_ends_everything_at_once() {
    let folder = tempdir().unwrap();
    let script = format!("trap '' TERM; {TREE}");
    let process = start(&script, folder.path());
    let ids = ids(folder.path()).await;
    let kill = process.kill(Duration::from_secs(30));
    let stopped = tokio::time::timeout(Duration::from_millis(50), kill).await;
    assert!(stopped.is_err());
    drop(process);
    all_end(ids).await;
}

#[tokio::test]
async fn a_released_process_goes_on() {
    let folder = tempdir().unwrap();
    let process = start("sleep 30 & echo $! > job", folder.path());
    let job = id_in(&folder.path().join("job")).await;
    assert_eq!(process.wait().await, 0);
    process.release();
    drop(process);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(is_alive(job));
    let ended = Command::new("kill").arg(job.to_string()).status().await;
    assert!(ended.unwrap().success());
}

#[tokio::test]
async fn a_program_that_starts_others_all_the_time_ends() {
    let folder = tempdir().unwrap();
    let script = "trap '' TERM; i=0; while [ $i -lt 300 ]; do i=$((i + 1)); sh -c 'trap \"\" TERM; echo $$ >> all; sleep 30' & \
                  sleep 0.02; done";
    let process = start(script, folder.path());
    let file = folder.path().join("all");
    let all = || std::fs::read_to_string(&file).unwrap_or_default();
    until("some children", || all().lines().count() > 5).await;
    process.kill(Duration::from_millis(200)).await;
    let count = all().lines().count();
    let living = || all().lines().any(|id| is_alive(id.parse().unwrap()));
    until("end of all children", || !living()).await;
    assert_eq!(all().lines().count(), count);
}

#[tokio::test]
async fn a_dropped_command_ends_its_tree() {
    let folder = tempdir().unwrap();
    let options = StatelessOptions {
        workdir: Some(folder.path().to_owned()),
        ..StatelessOptions::default()
    };
    let shell = ["/bin/bash".to_owned(), "-c".to_owned()];
    let run = run_stateless(&shell, TREE, &options);
    let ids = tokio::select! {
        result = run => panic!("{result:?}"),
        ids = ids(folder.path()) => ids,
    };
    all_end(ids).await;
}

#[tokio::test]
async fn output_during_a_kill_does_not_block_it() {
    let folder = tempdir().unwrap();
    // The answer to the request to end is larger than a pipe.
    let script = "trap 'head -c 300000 /dev/zero | tr \"\\0\" x; exit 5' TERM; \
                  echo ready; i=0; while [ $i -lt 200 ]; do i=$((i + 1)); sleep 0.05; done";
    let options = StatelessOptions {
        workdir: Some(folder.path().to_owned()),
        timeout: Some(Duration::from_millis(300)),
        ..StatelessOptions::default()
    };
    let shell = ["/bin/sh".to_owned(), "-c".to_owned()];
    let result = run_stateless(&shell, script, &options).await.unwrap();
    assert!(result.timed_out && result.truncated);
    assert_eq!(result.exit_code, 5);
    assert!(result.duration < GRACE);
}

/// The limit belongs to the program that uses this crate. The parent of this test has the value that it should have.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_end_of_a_tree_does_not_change_the_limit_for_open_files() {
    let folder = tempdir().unwrap();
    start(TREE, folder.path()).kill(GRACE).await;
    let limit = |id: u32| {
        let limits = std::fs::read_to_string(format!("/proc/{id}/limits")).unwrap();
        let line = limits
            .lines()
            .find(|line| line.starts_with("Max open files"));
        line.unwrap().to_owned()
    };
    assert_eq!(
        limit(std::process::id()),
        limit(std::os::unix::process::parent_id())
    );
}
