use agent_framework_testkit::in_another_process;
use agent_framework_tools::shell::{
    CommandHook, OutputLimits, ShellDecision, ShellError, ShellPolicy, ShellRequest,
};

use super::*;
use crate::records::Records;

#[tokio::test]
async fn test_start_creates_and_reuses_persistent_session() {
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        limits: OutputLimits {
            stdout: 1024,
            stderr: 2048,
        },
        ..docker.persistent()
    });
    tool.start().await.unwrap();
    let id = tool.session().unwrap().process_id().await.unwrap();
    tool.start().await.unwrap();
    assert_eq!(tool.session().unwrap().process_id().await, Some(id));
    assert_eq!(docker.commands(), ["run", "exec"]);
    let name = tool.container_name();
    assert_eq!(docker.calls()[1], strings(&["exec", "-i", name, "sh"]));
    let long = "head -c 4000 /dev/zero | tr '\\0' a; head -c 4000 /dev/zero | tr '\\0' b >&2";
    let result = tool.run(long, None).await.unwrap();
    let count = |text: &str, letter| text.matches(letter).count();
    assert_eq!(count(&result.stdout, "aa"), 512);
    assert_eq!(count(&result.stderr, "bb"), 1024);
}

#[tokio::test]
async fn test_start_container_passes_unsafe_extra_run_args_verbatim() {
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        unsafe_extra_run_args: strings(&["--network", "host"]),
        ..docker.persistent()
    });
    tool.start().await.unwrap();
    let call = &docker.calls()[0];
    let second = &call[position(call, "--network") + 1..];
    assert_eq!(after(second, "--network"), "host");
}

#[tokio::test]
async fn test_close_terminates_session_and_container() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    let id = tool.session().unwrap().process_id().await.unwrap();
    assert_eq!(docker.containers(), 1);
    tool.close().await.unwrap();
    assert!(!is_alive(id));
    assert!(tool.session().is_none());
    assert_eq!(docker.containers(), 0);
    // The tool can start again.
    let result = tool.run("printf again", None).await.unwrap();
    assert_eq!(result.stdout, "again");
    assert_eq!(docker.containers(), 1);
}

#[tokio::test]
async fn test_run_rejects_denied_commands() {
    let docker = Docker::new();
    let deny = |request: &ShellRequest| {
        assert_eq!(request.workdir.as_deref(), Some("/workspace"));
        Some(ShellDecision::Deny("blocked".to_owned()))
    };
    let tool = tool(DockerShellOptions {
        policy: ShellPolicy::new().with_custom(deny),
        ..docker.persistent()
    });
    let error = tool.run("danger", None).await.unwrap_err();
    assert!(matches!(error, ShellError::Rejected(reason) if reason == "blocked"));
    assert_eq!(docker.calls().len(), 0);
}

#[tokio::test]
async fn test_run_logs_audit_hook_failures_and_executes_persistent_command() {
    let records = Records::start();
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        on_command: Some(CommandHook::new(|command| {
            Err(format!("boom:{command}").into())
        })),
        ..docker.persistent()
    });
    let result = tool.run("echo hi", None).await.unwrap();
    assert_eq!((result.exit_code, &*result.stdout), (0, "hi"));
    assert!(records.has_text("on_command hook raised"));
}

#[tokio::test]
async fn test_start_container_success_logs_container_id() {
    let records = Records::start();
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    let name = tool.container_name();
    let text = format!("started docker container {name} (id=abcdef123456)");
    assert!(records.has_text(&text), "{:?}", records.all());
}

#[tokio::test]
async fn test_start_container_raises_when_runtime_fails() {
    let docker = Docker::new();
    docker.set("fail-run", "daemon unavailable\n");
    let tool = tool(docker.persistent());
    let error = tool.start().await.unwrap_err();
    assert!(matches!(error, ShellError::DockerNotAvailable(_)));
    let expected = "Failed to start container (7): daemon unavailable";
    assert_eq!(error.to_string(), expected);
    assert!(tool.session().is_none());
}

#[tokio::test]
async fn test_stop_container_returns_after_first_success() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    tool.close().await.unwrap();
    assert_eq!(docker.commands(), ["run", "exec", "rm"]);
}

#[tokio::test]
async fn test_stop_container_retries_when_first_attempt_fails() {
    // The log has the words of Docker only when the process allows private data.
    let test =
        "test_docker_shell_tool::session::test_stop_container_retries_when_first_attempt_fails";
    if !in_another_process(test, &[("ENABLE_SENSITIVE_DATA", "true")]) {
        return;
    }
    let records = Records::start();
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    docker.set("fail-rm", "still running");
    tool.close().await.unwrap();
    assert_eq!(docker.commands(), ["run", "exec", "rm", "rm"]);
    assert!(records.has_text("(rc=7, err=still running); retrying"));
    assert!(records.has_text("require manual cleanup"));
}

#[tokio::test]
async fn test_persistent_lifecycle_launches_the_configured_runtime() {
    let docker = Docker::new();
    let tool = tool(docker.persistent());
    tool.start().await.unwrap();
    tool.close().await.unwrap();
    // The program that stands in writes its calls only when it is the one that was configured.
    let name = tool.container_name();
    let calls = docker.calls();
    assert_eq!(calls[0][..2], strings(&["run", "-d"]));
    assert_eq!(calls[1][..3], strings(&["exec", "-i", name]));
    assert_eq!(calls[2], strings(&["rm", "-f", name]));
}
