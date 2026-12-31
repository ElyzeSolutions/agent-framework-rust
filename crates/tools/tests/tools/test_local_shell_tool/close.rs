use tempfile::tempdir;
use tokio::task::yield_now;

use super::*;
use crate::processes::{id_in, is_alive};

async fn wait_until_running(session: &ShellSession) {
    for _ in 0..1000 {
        let output = session.output().await.unwrap();
        if output.stdout_bytes().is_some_and(|bytes| bytes > 0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the command wrote nothing");
}

#[tokio::test]
async fn test_persistent_close_rejects_queued_commands() {
    for queue_during_close in [false, true] {
        let tool = tool(persistent());
        tool.start().await.unwrap();
        let session = tool.session().unwrap();
        let id = session.process_id().await.unwrap();
        let spawn = |command: &'static str| {
            let tool = Arc::clone(&tool);
            tokio::spawn(async move { tool.run(command, TIME).await })
        };
        let running = spawn("printf 'running\\n'; sleep 30");
        wait_until_running(&session).await;
        let mut queued = (!queue_during_close).then(|| spawn("printf queued"));
        yield_now().await;
        let closing = {
            let tool = Arc::clone(&tool);
            tokio::spawn(async move { tool.close().await })
        };
        yield_now().await;
        if queue_during_close {
            queued = Some(spawn("printf queued"));
            yield_now().await;
        }
        closing.await.unwrap().unwrap();
        session_error(running.await.unwrap());
        session_error(queued.unwrap().await.unwrap());
        assert!(tool.session().is_none());
        assert_eq!(session.process_id().await, None);
        assert!(!is_alive(id));

        let reopened = ask(&session, "printf reopened").await;
        assert_eq!((&*reopened.stdout, reopened.exit_code), ("reopened", 0));
    }
}

#[tokio::test]
async fn test_persistent_close_during_start_does_not_dispatch_command() {
    let folder = tempdir().unwrap();
    // A shell that is slow to start.
    let slow = "echo $$ > created; i=0; while [ $i -lt 1000 ]; do i=$((i + 1)); [ -e finish ] && break; sleep 0.01; done; exec sh";
    let options = SessionOptions {
        workdir: Some(folder.path().to_owned()),
        ..SessionOptions::default()
    };
    let session = ShellSession::new(strings(&["/bin/sh", "-c", slow]), options).unwrap();
    let session = Arc::new(session);
    let running = {
        let session = Arc::clone(&session);
        tokio::spawn(async move { session.run("echo 1 > unexpected", TIME).await })
    };
    let id = id_in(&folder.path().join("created")).await;
    let closing = {
        let session = Arc::clone(&session);
        tokio::spawn(async move { session.close().await })
    };
    yield_now().await;
    std::fs::write(folder.path().join("finish"), "").unwrap();
    session_error(running.await.unwrap());
    closing.await.unwrap();
    assert!(!folder.path().join("unexpected").exists());
    assert_eq!(session.process_id().await, None);
    assert!(!is_alive(id));
}
