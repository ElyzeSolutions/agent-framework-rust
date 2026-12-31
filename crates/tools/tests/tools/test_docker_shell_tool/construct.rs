use std::sync::Arc;

use agent_framework_core::ToolContext;
use agent_framework_core::types::JsonMap;
use agent_framework_tools::shell::{
    DockerShellTool, LocalShellOptions, LocalShellTool, OutputLimits, ShellApproval, ShellMode,
    ShellPolicy,
};
use serde_json::{Value, json};

use super::*;
use crate::host::FakeHost;

fn arguments(command: &str) -> JsonMap {
    JsonMap::from_iter([("command".to_owned(), command.into())])
}

fn problem(options: DockerShellOptions) -> String {
    DockerShellTool::new(options).unwrap_err().to_string()
}

#[tokio::test]
async fn test_dockershell_snapshots_unsafe_extra_run_args() {
    let docker = Docker::new();
    let mut unsafe_extra_run_args = strings(&["--network", "host"]);
    let tool = tool(DockerShellOptions {
        unsafe_extra_run_args: unsafe_extra_run_args.clone(),
        ..docker.stateless()
    });
    unsafe_extra_run_args.push("--privileged".to_owned());
    tool.run("true", None).await.unwrap();
    let call = &docker.calls()[0];
    position(call, "host");
    assert!(!call.contains(&"--privileged".to_owned()));
}

/// The container is the protection.
#[test]
fn test_docker_shell_tool_does_not_require_acknowledge_unsafe() {
    let tool = tool(DockerShellOptions {
        approval: ShellApproval::NotRequired,
        ..DockerShellOptions::new("/usr/bin/docker")
    });
    assert!(
        !tool
            .as_function(ShellFunction::default())
            .spec()
            .needs_approval
    );
}

#[test]
fn test_docker_shell_tool_generates_unique_container_names() {
    let first = tool(DockerShellOptions::new("/usr/bin/docker"));
    let second = tool(DockerShellOptions::new("/usr/bin/docker"));
    assert_ne!(first.container_name(), second.container_name());
    assert!(first.container_name().starts_with("af-shell-"));
}

#[test]
fn test_docker_shell_tool_implements_shell_executor_protocol() {
    let _executor: Arc<dyn ShellExecutor> = tool(DockerShellOptions::new("/usr/bin/docker"));
}

#[test]
fn test_as_function_carries_shell_kind() {
    let tool = tool(DockerShellOptions::new("/usr/bin/docker"));
    let function = tool.as_function(ShellFunction::default());
    let spec = function.spec();
    assert_eq!(spec.name, "run_shell");
    assert_eq!(spec.kind.as_deref(), Some("shell"));
    assert!(spec.needs_approval);
}

#[test]
fn test_as_function_kind_none_exposes_plain_function() {
    let plain = || ShellFunction {
        name: "bash".to_owned(),
        kind: None,
        ..ShellFunction::default()
    };
    let local = LocalShellTool::new(LocalShellOptions {
        mode: ShellMode::Stateless,
        approval: ShellApproval::NotRequired,
        acknowledge_unsafe: true,
        ..LocalShellOptions::default()
    });
    let docker = tool(DockerShellOptions::new("/usr/bin/docker"));
    for function in [
        docker.as_function(plain()),
        Arc::new(local.unwrap()).as_function(plain()),
    ] {
        assert_eq!(function.spec().name, "bash");
        assert_eq!(function.spec().kind, None);
    }
}

#[tokio::test]
async fn test_as_function_preserves_structured_shell_result() {
    let docker = Docker::new();
    let function = tool(docker.stateless()).as_function(ShellFunction::default());
    let command = "printf 'container output'; printf 'container error' >&2; exit 7";
    let result = function.invoke(arguments(command), ToolContext::default());
    let result = result.await.unwrap();
    let [content] = result.as_slice() else {
        panic!("{result:?}");
    };
    let expected = json!({
        "stdout": "container output",
        "stderr": "container error",
        "exit_code": 7,
        "truncated": false,
        "timed_out": false,
    });
    let properties = Value::Object(content.additional_properties.clone());
    assert_eq!(properties, expected);
    let raw = function.invoke_raw(arguments(command), ToolContext::default());
    let raw = raw.await.unwrap();
    assert_eq!(raw.as_str(), content.as_text());
    assert!(raw.as_str().unwrap().contains("exit_code: 7"), "{raw}");
}

#[test]
fn test_docker_rejects_invalid_output_limit_before_execution() {
    for (stdout, stderr, name) in [(0, 1024, "stdout"), (1024, 0, "stderr")] {
        let text = problem(DockerShellOptions {
            limits: OutputLimits { stdout, stderr },
            ..DockerShellOptions::new("/usr/bin/docker")
        });
        assert!(text.contains(name) && text.contains("positive"), "{text}");
    }
}

#[tokio::test]
async fn test_as_function_surfaces_command_errors() {
    let docker = Docker::new();
    let tool = tool(DockerShellOptions {
        policy: ShellPolicy::new().with_denylist(["pwd"]).unwrap(),
        ..docker.persistent()
    });
    let function = tool.as_function(ShellFunction::default());
    let result = function.invoke_raw(arguments("pwd"), ToolContext::default());
    let result = result.await.unwrap();
    let result = result.as_str().unwrap();
    assert!(
        result.starts_with("Command rejected by policy: "),
        "{result}"
    );
    assert!(function.spec().description.contains("persistent session"));
}

#[test]
fn test_docker_binary_must_be_a_full_path_on_posix() {
    for binary in ["docker", "podman", "bin/docker", "./docker"] {
        let text = problem(DockerShellOptions {
            host: Arc::new(FakeHost::default()),
            ..DockerShellOptions::new(binary)
        });
        assert!(text.contains("docker_binary must be a full path"), "{text}");
    }
}

#[test]
fn test_docker_binary_must_be_a_full_path_with_an_extension_on_windows() {
    let files = [r"C:\Runtimes\docker.exe", r".\docker.exe", "docker.exe"];
    let host = Arc::new(FakeHost::windows(r"C:\Runtimes", &files));
    for binary in [
        "docker",
        "docker.exe",
        r"bin\docker.exe",
        r".\docker.exe",
        "C:docker.exe",
        r"\docker.exe",
        r"C:\Runtimes\docker",
    ] {
        let text = problem(DockerShellOptions {
            host: Arc::<FakeHost>::clone(&host),
            ..DockerShellOptions::new(binary)
        });
        assert!(text.contains("docker_binary must be a full path"), "{text}");
    }
}
