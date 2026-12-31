//! The end of commands that do not end by themselves.

use agent_framework_testkit::in_another_process;

use super::*;
use crate::records::Records;

const SHORT: Option<Duration> = Some(Duration::from_millis(500));

/// Writes its id and then waits.
fn waiting(docker: &Docker) -> String {
    format!("echo $$ > '{}'; exec sleep 20", docker.file("id").display())
}

/// With a short time for each command that cleans up.
fn hasty(docker: &Docker) -> DockerShellOptions {
    DockerShellOptions {
        cleanup_time: Duration::from_millis(500),
        ..docker.stateless()
    }
}

/// An output that cannot be read ends in the same way. That is a test of `capture`, because a real pipe does not fail.
#[tokio::test]
async fn test_docker_stateless_failure_stops_container_and_local_client() {
    let docker = Docker::new();
    let tool = tool(docker.stateless());
    let (command, file) = (waiting(&docker), docker.file("id"));
    let id = tokio::select! {
        result = tool.run(&command, None) => panic!("{result:?}"),
        id = id_in(&file) => id,
    };
    until("end of the command", || !is_alive(id)).await;
    // Nobody waits for the answer here, so the container goes away with one command and no question.
    tool.close().await.unwrap();
    assert_eq!(docker.containers(), 0);
    let calls = docker.calls();
    let name = after(&calls[0], "--name");
    assert_eq!(calls[1], strings(&["rm", "-f", name]));
}

/// A cleanup that does not come to its end is stopped, and it does not hide the result of the command.
#[tokio::test]
async fn test_docker_cleanup_reader_failure_stops_cleanup_process() {
    let docker = Docker::new();
    docker.set("fail-kill", "no");
    docker.set("hang-rm", "");
    let tool = tool(hasty(&docker));
    let result = tool.run(&waiting(&docker), SHORT).await.unwrap();
    assert!(result.timed_out);
    for name in ["id-rm", "id"] {
        let id = id_in(&docker.file(name)).await;
        assert!(!is_alive(id), "{name}");
    }
}

#[tokio::test]
async fn test_docker_cancellation_stops_cleanup_process() {
    for command in ["kill", "rm"] {
        let docker = Docker::new();
        docker.set("fail-kill", "no");
        docker.set(&format!("hang-{command}"), "");
        let tool = tool(docker.stateless());
        let file = docker.file(&format!("id-{command}"));
        let command = waiting(&docker);
        let cleanup = tokio::select! {
            result = tool.run(&command, SHORT) => panic!("{result:?}"),
            id = id_in(&file) => id,
        };
        let victim = id_in(&docker.file("id")).await;
        until("end", || !is_alive(cleanup) && !is_alive(victim)).await;
    }
}

#[tokio::test]
async fn test_run_stateless_timeout_reaps_container_when_kill_fails() {
    // The log has the words of Docker only when the process allows private data.
    let test = "test_docker_shell_tool::cleanup::test_run_stateless_timeout_reaps_container_when_kill_fails";
    if !in_another_process(test, &[("ENABLE_SENSITIVE_DATA", "true")]) {
        return;
    }
    let records = Records::start();
    let docker = Docker::new();
    docker.set("fail-kill", "no");
    docker.set("fail-rm", "rm failed");
    let tool = tool(docker.stateless());
    let command = format!("printf partial; printf error >&2; {}", waiting(&docker));
    let result = tool.run(&command, SHORT).await.unwrap();
    assert!(result.timed_out);
    assert_ne!(result.exit_code, 0);
    assert_eq!((&*result.stdout, &*result.stderr), ("partial", "error"));
    assert_eq!(docker.commands(), ["run", "kill", "rm"]);
    assert!(records.has_text("did not succeed; attempting docker rm -f"));
    assert!(records.has_text("(rc=7, err=rm failed); container may be leaked"));
}

#[tokio::test]
async fn test_run_stateless_timeout_handles_kill_and_reaper_timeouts() {
    let records = Records::start();
    let docker = Docker::new();
    docker.set("hang-kill", "");
    docker.set("hang-rm", "");
    let tool = tool(hasty(&docker));
    let result = tool.run(&waiting(&docker), SHORT).await.unwrap();
    assert!(result.timed_out);
    assert_ne!(result.exit_code, 0);
    assert_eq!((&*result.stdout, &*result.stderr), ("", ""));
    for name in ["id-kill", "id-rm", "id"] {
        assert!(!is_alive(id_in(&docker.file(name)).await), "{name}");
    }
    assert!(records.has_text("(timed out); container may be leaked"));
}

#[tokio::test]
async fn test_stateless_cleanup_launches_the_configured_runtime() {
    let docker = Docker::new();
    docker.set("fail-kill", "no");
    let tool = tool(docker.stateless());
    tool.run(&waiting(&docker), SHORT).await.unwrap();
    let calls = docker.calls();
    let name = after(&calls[0], "--name");
    assert_eq!(calls[1], strings(&["kill", "--signal", "KILL", name]));
    assert_eq!(calls[2], strings(&["rm", "-f", name]));
    assert!(!is_alive(id_in(&docker.file("id")).await));
}
