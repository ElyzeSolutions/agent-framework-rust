use std::collections::BTreeMap;

use agent_framework_tools::shell::OutputLimits;
use agent_framework_tools::shell::parts::truncate_head_tail;

use super::*;
use crate::stdin::with_stdin;

#[tokio::test]
async fn test_start_and_close_are_noops_in_stateless_mode() {
    let docker = Docker::new();
    let tool = tool(docker.stateless());
    tool.start().await.unwrap();
    tool.close().await.unwrap();
    assert_eq!(docker.calls().len(), 0);
}

#[tokio::test]
async fn test_run_dispatches_to_private_stateless_runner() {
    let docker = Docker::new();
    let tool = tool(docker.stateless());
    let time = Some(Duration::from_secs(9));
    let result = tool.run("echo ok", time).await.unwrap();
    assert_eq!((result.exit_code, &*result.stdout), (0, "ok\n"));
    assert!(tool.session().is_none());
    assert_eq!(docker.commands(), ["run"]);
}

#[tokio::test]
async fn test_run_stateless_builds_expected_argv() {
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        image: "alpine:3".to_owned(),
        host_workdir: Some("/repo".into()),
        mount_readonly: false,
        env: BTreeMap::from([("AF_TEST".to_owned(), "1".to_owned())]),
        ..docker.stateless()
    });
    let command = "echo hello; echo warning >&2; exit 3";
    let result = tool.run(command, None).await.unwrap();
    let call = &docker.calls()[0];
    assert_eq!(call[..3], strings(&["run", "--rm", "-i"]));
    assert_eq!(after(call, "-v"), "/repo:/workspace:rw");
    assert_eq!(after(call, "-e"), "AF_TEST=1");
    assert!(call.ends_with(&strings(&["alpine:3", "sh", "-c", command])));
    assert_eq!(result.stdout, "hello\n");
    assert_eq!(result.stderr, "warning\n");
    assert_eq!(result.exit_code, 3);
    assert!(!result.timed_out && !result.truncated);
}

/// That the buffers never hold more than their limits is a test of the buffers.
#[tokio::test]
async fn test_docker_stateless_bounds_both_host_output_buffers() {
    let docker = Docker::new();
    for (stdout, stderr) in [(17, 33), (33, 17)] {
        let tool = tool(DockerShellOptions {
            limits: OutputLimits { stdout, stderr },
            ..docker.stateless()
        });
        let fill = |letter| format!("head -c 65536 /dev/zero | tr '\\0' {letter}");
        let command = format!("{}; {} >&2", fill('a'), fill('b'));
        let result = tool.run(&command, None).await.unwrap();
        assert!(result.truncated && result.exit_code == 0);
        let expected = |letter: &str, limit| {
            let full = letter.repeat(65536);
            truncate_head_tail(full.as_bytes(), limit).unwrap().0
        };
        assert_eq!(result.stdout, expected("a", stdout));
        assert_eq!(result.stderr, expected("b", stderr));
    }
}

#[tokio::test]
async fn test_run_stateless_places_unsafe_extra_args_after_isolation_defaults() {
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        image: "alpine:3".to_owned(),
        unsafe_extra_run_args: strings(&["--label", "team=af"]),
        ..docker.stateless()
    });
    tool.run("echo hi", None).await.unwrap();
    let call = &docker.calls()[0];
    assert!(call.ends_with(&strings(&["alpine:3", "sh", "-c", "echo hi"])));
    assert_last(call, "--label");
    assert!(position(call, "--label") < position(call, "alpine:3"));
}

#[tokio::test]
async fn test_run_stateless_passes_unsafe_extra_run_args_verbatim() {
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        image: "alpine:3".to_owned(),
        unsafe_extra_run_args: strings(&["--entrypoint", "/bin/custom"]),
        ..docker.stateless()
    });
    tool.run("echo hi", None).await.unwrap();
    let call = &docker.calls()[0];
    assert_eq!(after(call, "--entrypoint"), "/bin/custom");
    assert!(position(call, "--entrypoint") < position(call, "alpine:3"));
}

#[tokio::test]
async fn test_run_stateless_sets_stdin_to_devnull() {
    let docker = Docker::new();
    let tool = tool(docker.stateless());
    let time = Some(Duration::from_secs(5));
    let result = with_stdin(tool.run("echo hi", time)).await.unwrap();
    assert_eq!((result.timed_out, &*result.stdout), (false, "hi\n"));
    let input = std::fs::read(docker.file("input")).unwrap();
    assert_eq!(input.len(), 0);
}
