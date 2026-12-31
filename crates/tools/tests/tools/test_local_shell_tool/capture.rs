use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll};
use std::time::Instant;

use agent_framework_tools::process::{Pipes, Process};
use agent_framework_tools::shell::OutputLimits;
use agent_framework_tools::shell::parts::{
    CaptureOptions, CommandOutput, SessionOutput, StatelessOptions, Stream, capture, run_stateless,
};
use tempfile::tempdir;
use tokio::io::{AsyncRead, AsyncWriteExt, ReadBuf, empty};
use tokio::process::Command;

use super::*;
use crate::processes::{id_in, is_alive, until};
use crate::records::Records;

/// A pipe that breaks.
struct Broken;

impl AsyncRead for Broken {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Err(io::Error::other("pipe failed")))
    }
}

fn start(script: &str, folder: &Path) -> (Process, Pipes) {
    let mut command = Command::new("/bin/bash");
    command.args(["-c", script]).current_dir(folder);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Process::start(command).unwrap()
}

/// Leaves the tree of its shell and writes until the reader is gone. Then it says so in a file.
pub const DETACHED: &str = "set -m; sh -c 'trap \"\" PIPE; echo $$ > detached; \
                            i=0; while [ $i -lt 200 ]; do i=$((i + 1)); sleep 0.05; \
                            echo x 2> /dev/null || { touch closed; exec sleep 5 > /dev/null 2>&1; }; done' &";

#[tokio::test]
async fn test_stateless_timeout_or_cancellation_preserves_reader_ownership() {
    let folder = tempdir().unwrap();
    let options = StatelessOptions {
        workdir: Some(folder.path().to_owned()),
        timeout: Some(Duration::from_millis(500)),
        ..StatelessOptions::default()
    };
    let shell = strings(&["/bin/sh", "-c"]);
    let command = "echo $$ > id; printf partial; printf error >&2; exec sleep 30";
    let result = run_stateless(&shell, command, &options).await.unwrap();
    assert!(result.timed_out);
    assert_eq!((&*result.stdout, &*result.stderr), ("partial", "error"));
    let id = folder.path().join("id");
    assert!(!is_alive(id_in(&id).await));

    std::fs::remove_file(&id).unwrap();
    let running = tokio::spawn(async move { run_stateless(&shell, command, &options).await });
    let id = id_in(&id).await;
    assert!(is_alive(id));
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    until("end of the command", || !is_alive(id)).await;
}

#[tokio::test]
async fn test_persistent_discards_idle_output_before_next_command() {
    let output = SessionOutput::default();
    let idle = "idle".repeat(16384);
    output.read(idle.as_bytes(), Stream::Stdout).await;
    output.read(idle.as_bytes(), Stream::Stderr).await;
    assert_eq!(output.stdout_bytes(), None);
    let limits = OutputLimits {
        stdout: 16,
        stderr: 32,
    };
    output.begin(CommandOutput::new("marker", limits));
    output.read(&b"next\nmarker_0\n"[..], Stream::Stdout).await;
    let command = output.end().unwrap().unwrap();
    assert_eq!(command.stdout().format(), ("next".to_owned(), false));
    assert_eq!(command.stderr().format(), (String::new(), false));
    assert_eq!(command.exit_code(), Some(0));
}

#[tokio::test]
async fn test_capture_cleanup_does_not_wait_forever_for_inherited_pipe() {
    let records = Records::start();
    let folder = tempdir().unwrap();
    let (process, _) = start("exit 0", folder.path());
    process.wait().await;
    // Another program still has the other end.
    let (mut held, stdout) = tokio::io::duplex(64);
    held.write_all(b"partial").await.unwrap();
    let (_held, stderr) = tokio::io::duplex(64);
    let options = CaptureOptions {
        timeout: Some(Duration::from_millis(10)),
        drain: Duration::from_millis(10),
        ..CaptureOptions::default()
    };
    let captured = capture(&process, Some(stdout), Some(stderr), options)
        .await
        .unwrap();
    assert_eq!(captured.stdout.format(), ("partial".to_owned(), false));
    assert!(records.has_text("did not close after termination"));
    assert!(held.write_all(b"more").await.is_err());
}

#[tokio::test]
async fn test_capture_closes_real_inherited_pipes_repeatedly() {
    for _ in 0..3 {
        let folder = tempdir().unwrap();
        let (process, pipes) = start(DETACHED, folder.path());
        assert_eq!(process.wait().await, 0);
        let detached = id_in(&folder.path().join("detached")).await;
        let options = CaptureOptions {
            timeout: Some(Duration::from_millis(100)),
            drain: Duration::from_millis(10),
            ..CaptureOptions::default()
        };
        let started = Instant::now();
        let captured = capture(&process, pipes.stdout, pipes.stderr, options)
            .await
            .unwrap();
        assert!(captured.timed_out && started.elapsed() < Duration::from_secs(2));
        until("closed pipe", || folder.path().join("closed").exists()).await;
        assert!(is_alive(detached));
        let end = Command::new("kill")
            .arg(detached.to_string())
            .status()
            .await;
        assert!(end.unwrap().success());
    }
}

#[tokio::test]
async fn test_capture_closes_output_with_other_stream_discarded() {
    for missing in ["stdout", "stderr"] {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "echo normal; echo error >&2"]);
        let pipe = |name| {
            if name == missing {
                Stdio::null()
            } else {
                Stdio::piped()
            }
        };
        command.stdout(pipe("stdout")).stderr(pipe("stderr"));
        let (process, pipes) = Process::start(command).unwrap();
        let options = CaptureOptions::default();
        let captured = capture(&process, pipes.stdout, pipes.stderr, options)
            .await
            .unwrap();
        let expected = |name, text| if name == missing { "" } else { text };
        assert_eq!(captured.stdout.format().0, expected("stdout", "normal\n"));
        assert_eq!(captured.stderr.format().0, expected("stderr", "error\n"));
    }
}

#[tokio::test]
async fn test_run_stateless_reader_failure_is_reported_and_cleans_up() {
    let folder = tempdir().unwrap();
    let (process, _) = start("exec sleep 30", folder.path());
    let options = CaptureOptions::default();
    let error = capture(&process, Some(empty()), Some(Broken), options)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "pipe failed");
    assert_eq!(process.exit_code(), Some(-15));
}

#[tokio::test]
async fn test_persistent_reader_failure_stops_session_and_is_reported() {
    let tool = tool(persistent());
    tool.start().await.unwrap();
    let session = tool.session().unwrap();
    let id = session.process_id().await.unwrap();
    session
        .output()
        .await
        .unwrap()
        .read(Broken, Stream::Stderr)
        .await;
    let error = session_error(tool.run("printf hello", None).await);
    assert!(
        error.contains("failed to read persistent shell output"),
        "{error}"
    );
    assert_eq!(session.process_id().await, None);
    assert!(!is_alive(id));
    // The next command has a new shell without the error.
    assert_eq!(run(&tool, "printf hello").await.stdout, "hello");
}
