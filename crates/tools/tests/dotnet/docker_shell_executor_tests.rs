use std::collections::BTreeMap;

use agent_framework_tools::shell::parts::command_arguments;
use agent_framework_tools::shell::{DockerShellOptions, DockerShellTool};

#[test]
fn ctor_rejects_null_or_whitespace_path() {
    for path in ["", "   "] {
        let error = DockerShellTool::new(DockerShellOptions::new(path)).unwrap_err();
        assert!(error.to_string().contains("docker_binary"), "{error}");
    }
}

#[test]
fn build_run_argv_stateless_preserves_workspace_and_environment_async() {
    let options = DockerShellOptions {
        host_workdir: Some("/tmp/workspace with spaces".into()),
        workdir: "/project".to_owned(),
        memory: "134217728b".to_owned(),
        env: BTreeMap::from([("GREET".to_owned(), "hello world".to_owned())]),
        ..DockerShellOptions::new("/usr/bin/docker")
    };
    let arguments = command_arguments(&options, "per-call", "echo hi");
    let after = |option: &str| {
        let position = arguments.iter().position(|argument| argument == option);
        arguments[position.unwrap() + 1].as_str()
    };
    assert_eq!(after("--name"), "per-call");
    assert_eq!(after("--workdir"), "/project");
    assert_eq!(after("-v"), "/tmp/workspace with spaces:/project:ro");
    assert_eq!(after("-e"), "GREET=hello world");
    assert_eq!(after("--memory"), "134217728b");
    assert_eq!(after("--network"), "none");
    assert!(arguments.contains(&"--read-only".to_owned()));
}

#[test]
fn ctor_respects_explicit_container_name_async() {
    let tool = DockerShellTool::new(DockerShellOptions {
        container_name: Some("my-explicit-name".to_owned()),
        ..DockerShellOptions::new("/usr/bin/docker")
    });
    assert_eq!(tool.unwrap().container_name(), "my-explicit-name");
}
