use agent_framework_tools::shell::OutputLimits;
use tempfile::tempdir;

use super::*;
use crate::processes::{id_in, is_alive, until};

#[tokio::test]
async fn test_persistent_preserves_cwd_and_exports_across_calls() {
    let folder = tempdir().unwrap();
    let tool = tool(LocalShellOptions {
        workdir: Some(folder.path().to_owned()),
        keep_directory: true,
        ..persistent()
    });
    run(&tool, "export AGENT_FRAMEWORK_TEST_MARKER=xyz").await;
    let result = run(&tool, "echo $AGENT_FRAMEWORK_TEST_MARKER").await;
    assert_eq!(result.stdout, "xyz");
    let sub = folder.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    run(&tool, "cd sub").await;
    let result = run(&tool, "pwd").await;
    assert_eq!(real(result.stdout), real(sub));
}

#[tokio::test]
async fn test_concurrent_first_calls_do_not_spawn_two_sessions() {
    let tool = tool(persistent());
    let (one, two) = tokio::join!(run(&tool, "echo $$"), run(&tool, "echo $$"));
    assert_ne!(one.stdout, "");
    assert_eq!(one.stdout, two.stdout);
}

#[tokio::test]
async fn test_persistent_resets_workdir_each_call_by_default() {
    let folder = tempdir().unwrap();
    std::fs::create_dir(folder.path().join("sub")).unwrap();
    let tool = tool(LocalShellOptions {
        workdir: Some(folder.path().to_owned()),
        ..persistent()
    });
    let result = run(&tool, "cd sub && pwd").await;
    assert_eq!(real(result.stdout), real(folder.path().join("sub")));
    let result = run(&tool, "pwd").await;
    assert_eq!(real(result.stdout), real(folder.path()));
}

#[tokio::test]
async fn test_persistent_workdir_reset_does_not_restrict_file_access() {
    let folder = tempdir().unwrap();
    let workdir = folder.path().join("work");
    std::fs::create_dir(&workdir).unwrap();
    let outside = folder.path().join("outside.txt");
    std::fs::write(&outside, "outside-content").unwrap();
    let tool = tool(LocalShellOptions {
        workdir: Some(workdir.clone()),
        ..persistent()
    });
    let moved = run(&tool, "cd .. && pwd && cat outside.txt").await;
    let (path, content) = moved.stdout.split_once('\n').unwrap();
    assert_eq!(real(path), real(folder.path()));
    assert_eq!(content, "outside-content");
    let by_path = run(&tool, &format!("cat '{}'", text(&outside))).await;
    assert_eq!(by_path.stdout, "outside-content");
    let result = run(&tool, "pwd").await;
    assert_eq!(real(result.stdout), real(workdir));
}

#[tokio::test]
async fn test_persistent_queued_command_restarts_after_session_recovery() {
    // The shell cannot come back from the first command, so it must end.
    let timeout = ("trap '' INT; sleep 30", 128);
    let overflow = "printf '%8192s' overflow; sleep 1";
    for (command, stderr) in [timeout, (overflow, 1), (overflow, 8192)] {
        let is_timeout = command == timeout.0;
        let tool = tool(LocalShellOptions {
            limits: OutputLimits {
                stdout: 128,
                stderr,
            },
            ..persistent()
        });
        tool.start().await.unwrap();
        let session = tool.session().unwrap();
        let id = session.process_id().await.unwrap();
        let time = if is_timeout {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(10)
        };
        let (failed, recovered) = tokio::join!(
            tool.run(command, Some(time)),
            tool.run("printf recovered", TIME)
        );
        let failed = failed.unwrap();
        assert_eq!(
            (failed.timed_out, failed.truncated),
            (is_timeout, !is_timeout)
        );
        assert_eq!(failed.exit_code, if is_timeout { 124 } else { -1 });
        let recovered = recovered.unwrap();
        assert_eq!(recovered.stdout, "recovered");
        assert_eq!(recovered.exit_code, 0);
        assert!(!is_alive(id));
        assert_ne!(session.process_id().await, Some(id));
    }
}

/// Python keeps the child of an ended shell and only stops reading. Here the child ends too, when the next shell starts.
#[tokio::test]
async fn test_persistent_restart_cancels_readers_from_exited_shell() {
    let folder = tempdir().unwrap();
    let session = ShellSession::new(
        strings(&["/bin/sh"]),
        SessionOptions {
            workdir: Some(folder.path().to_owned()),
            ..SessionOptions::default()
        },
    );
    let session = session.unwrap();
    // The child holds the output of the shell after the shell ended.
    let first = "(i=0; while [ $i -lt 1000 ]; do i=$((i + 1)); [ -e release ] && printf stale; sleep 0.01; done) & \
                 echo $! > child; (sleep 0.2; kill -9 $$) &";
    assert_eq!(ask(&session, first).await.exit_code, 0);
    let child = id_in(&folder.path().join("child")).await;
    let mut ended = false;
    for _ in 0..500 {
        ended = session.process_id().await.is_none();
        if ended {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(ended && is_alive(child));
    std::fs::write(folder.path().join("release"), "").unwrap();
    let result = ask(&session, "printf started; sleep 0.2; printf recovered").await;
    assert_eq!((&*result.stdout, result.exit_code), ("startedrecovered", 0));
    until("end of the child", || !is_alive(child)).await;
}

#[tokio::test]
async fn test_windows_timeout_sentinel_does_not_reuse_exiting_process() {
    let options = SessionOptions {
        close_after_timeout: true,
        ..SessionOptions::default()
    };
    let session = ShellSession::new(strings(&["/bin/sh"]), options).unwrap();
    session.start().await.unwrap();
    let id = session.process_id().await.unwrap();
    let command = "trap ':' INT; sleep 30";
    let (first, second) = tokio::join!(
        session.run(command, Some(Duration::from_millis(500))),
        session.run("printf recovered", TIME)
    );
    let first = first.unwrap();
    // The shell answered, and it is not used again all the same.
    assert_eq!((first.timed_out, first.exit_code), (true, 130));
    let second = second.unwrap();
    assert_eq!((&*second.stdout, second.exit_code), ("recovered", 0));
    assert!(!is_alive(id));
    assert_ne!(session.process_id().await, Some(id));
}

#[tokio::test]
async fn test_posix_graceful_timeout_preserves_shell_state() {
    let session = session(&["/bin/sh"]);
    session.start().await.unwrap();
    let id = session.process_id().await;
    let command = "export RETAINED=value; trap ':' INT; sleep 30";
    let first = session.run(command, Some(Duration::from_millis(500))).await;
    assert!(first.unwrap().timed_out);
    assert_eq!(ask(&session, "printf \"$RETAINED\"").await.stdout, "value");
    assert_eq!(session.process_id().await, id);
}
