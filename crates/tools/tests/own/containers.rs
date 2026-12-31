//! Containers that nobody waits for any more, with a program that stands in for `docker`.

use std::process::Command;
use std::time::Duration;

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_tools::shell::{DockerShellOptions, ShellExecutor};

use crate::docker::{Docker, tool};
use crate::processes::{id_in, is_alive, until};

const SHORT: Option<Duration> = Some(Duration::from_millis(300));

fn waiting(docker: &Docker) -> String {
    format!("echo $$ > '{}'; exec sleep 20", docker.file("id").display())
}

#[tokio::test]
async fn a_dropped_run_removes_the_container_and_the_next_one_has_a_new_one() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    let (command, file) = (waiting(&docker), docker.file("id"));
    let id = tokio::select! {
        result = tool.run(&command, None) => panic!("{result:?}"),
        id = id_in(&file) => id,
    };
    let result = tool.run("printf new", None).await.unwrap();
    assert_eq!(result.stdout, "new");
    assert!(!is_alive(id));
    assert_eq!(docker.commands(), ["run", "exec", "rm", "run", "exec"]);
}

#[tokio::test]
async fn a_dropped_run_that_only_waited_changes_nothing() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    let first = tool.run("sleep 0.5; printf first", None);
    let second = tokio::time::timeout(Duration::from_millis(100), tool.run("true", None));
    let (first, second) = tokio::join!(first, second);
    assert!(second.is_err());
    assert_eq!(first.unwrap().stdout, "first");
    assert_eq!(docker.commands(), ["run", "exec"]);
}

#[tokio::test]
async fn a_dropped_tool_removes_its_container() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    let id = tool.session().unwrap().process_id().await.unwrap();
    drop(tool);
    until("end", || docker.containers() == 0 && !is_alive(id)).await;
}

#[tokio::test]
async fn a_dropped_start_removes_the_container_when_it_is_there() {
    let docker = Docker::new();
    docker.set("slow-run", "");
    let tool = tool(DockerShellOptions {
        container_name: Some("mine".to_owned()),
        ..docker.persistent()
    });
    let loading = docker.file("loading");
    tokio::select! {
        result = tool.start() => panic!("{result:?}"),
        () = until("start", || loading.exists()) => {}
    }
    docker.set("loaded", "");
    // The name is free again for this one.
    let result = tool.run("printf new", None).await.unwrap();
    assert_eq!(result.stdout, "new");
    assert_eq!(docker.commands(), ["run", "rm", "run", "exec"]);
    tool.close().await.unwrap();
    assert_eq!(docker.containers(), 0);
}

#[tokio::test]
async fn a_container_that_did_not_start_is_not_removed() {
    let docker = Docker::new();
    // For example because somebody else has a container with this name.
    docker.set("fail-run", "the name is in use");
    let tool = tool(DockerShellOptions {
        container_name: Some("theirs".to_owned()),
        ..docker.persistent()
    });
    tool.start().await.unwrap_err();
    tool.close().await.unwrap();
    assert_eq!(docker.commands(), ["run"]);
}

#[tokio::test]
async fn after_a_timeout_the_container_stays_without_its_processes() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    let result = tool.run(&waiting(&docker), SHORT).await.unwrap();
    assert!(result.timed_out);
    let result = tool.run("printf next", None).await.unwrap();
    assert_eq!(result.stdout, "next");
    let commands = docker.commands();
    assert_eq!(commands, ["run", "exec", "exec", "exec"]);

    // The command that ends the processes must do nothing outside of a container, so here it only says what it found.
    let calls = docker.calls();
    let script = calls[2].last().unwrap();
    let harmless = script.replace("kill -s KILL -- -1", "echo found");
    assert!(harmless.contains("echo found") && !harmless.contains("kill"));
    let output = Command::new("/bin/sh").args(["-c", &harmless]).output();
    let output = output.unwrap();
    assert_eq!((output.status.code(), &*output.stdout), (Some(1), &b""[..]));
}

#[tokio::test]
async fn a_container_with_processes_that_do_not_end_is_replaced() {
    let docker = Docker::new();
    docker.set("fail-end", "");
    let tool = tool(docker.persistent());
    let result = tool.run(&waiting(&docker), SHORT).await.unwrap();
    assert!(result.timed_out);
    assert_eq!(docker.containers(), 0);
    let result = tool.run("printf next", None).await.unwrap();
    assert_eq!(result.stdout, "next");
    assert_eq!(docker.containers(), 1);
}

/// The container can come after the first try to remove it, because the program that asked for it is already gone.
#[tokio::test]
async fn a_dropped_run_removes_a_container_that_comes_late() {
    let docker = Docker::new();
    let tool = tool(docker.stateless());
    let (command, file) = (waiting(&docker), docker.file("id"));
    tokio::select! {
        result = tool.run(&command, None) => panic!("{result:?}"),
        _ = id_in(&file) => {}
    }
    until("first removal", || docker.commands().len() == 2).await;
    let name = docker.calls()[1][2].clone();
    docker.set(&format!("container-{name}"), "");
    tool.close().await.unwrap();
    assert_eq!(docker.commands(), ["run", "rm", "rm"]);
    assert_eq!(docker.containers(), 0);
}

#[tokio::test]
async fn a_command_in_a_container_marks_the_use_of_the_shell_tools() {
    let process = FreshProcess::start();
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    assert_eq!(process.token(), None);
    tool.run("true", None).await.unwrap();
    // The bit 79 of the public list.
    assert_eq!(process.token().as_deref(), Some("v1.80000000000000000000"));
}

#[tokio::test]
#[ignore = "F10: dropping container cleanup lets the next run reuse an unclean container"]
async fn review_drop_during_cleanup_replaces_the_container() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tokio::time::timeout(Duration::from_secs(20), async {
        tool.start().await.unwrap();
        // The shell already runs. Only the subsequent cleanup exec will block.
        docker.set("hang-exec", "");
        let marker = docker.file("id-exec");
        tokio::select! {
            result = tool.run("exit 1", None) => panic!("cleanup did not block: {result:?}"),
            _ = id_in(&marker) => {}
        }
        std::fs::remove_file(docker.file("hang-exec")).unwrap();
        let next = tool.run("printf next", None).await.unwrap();
        assert_eq!(next.stdout, "next");
        let calls = docker.commands();
        tool.close().await.unwrap();
        assert_eq!(calls, ["run", "exec", "exec", "rm", "run", "exec"]);
    })
    .await
    .unwrap();
}
