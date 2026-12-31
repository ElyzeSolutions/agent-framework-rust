use std::collections::BTreeMap;

use agent_framework_tools::shell::parts::{Input, exec_arguments, run_arguments};

use super::*;

#[test]
fn test_build_run_argv_minimal_defaults() {
    let options = DockerShellOptions {
        image: "ubuntu:24.04".to_owned(),
        ..DockerShellOptions::new("docker")
    };
    let arguments = run_arguments(&options, "af-shell-test");
    assert_eq!(arguments[..4], strings(&["docker", "run", "-d", "--rm"]));
    assert_eq!(after(&arguments, "--name"), "af-shell-test");
    assert_eq!(after(&arguments, "--network"), "none");
    assert_eq!(after(&arguments, "--user"), "65534:65534");
    assert_eq!(after(&arguments, "--memory"), "512m");
    assert_eq!(after(&arguments, "--pids-limit"), "256");
    assert_eq!(after(&arguments, "--cap-drop"), "ALL");
    assert_eq!(after(&arguments, "--security-opt"), "no-new-privileges");
    assert_eq!(
        after(&arguments, "--tmpfs"),
        "/tmp:rw,nosuid,nodev,size=64m"
    );
    assert_eq!(after(&arguments, "--workdir"), "/workspace");
    position(&arguments, "--read-only");
    assert!(!arguments.contains(&"-v".to_owned()));
    let last = strings(&["ubuntu:24.04", "sleep", "infinity"]);
    assert!(arguments.ends_with(&last));
}

#[test]
fn test_build_run_argv_with_host_workdir_readonly() {
    let options = DockerShellOptions {
        workdir: "/work".to_owned(),
        host_workdir: Some("/tmp/host".into()),
        ..DockerShellOptions::new("docker")
    };
    let arguments = run_arguments(&options, "x");
    assert_eq!(after(&arguments, "-v"), "/tmp/host:/work:ro");
}

#[test]
fn test_build_run_argv_with_host_workdir_writable() {
    let options = DockerShellOptions {
        workdir: "/work".to_owned(),
        host_workdir: Some("/data".into()),
        mount_readonly: false,
        read_only_root: false,
        ..DockerShellOptions::new("docker")
    };
    let arguments = run_arguments(&options, "x");
    assert_eq!(after(&arguments, "-v"), "/data:/work:rw");
    assert!(!arguments.contains(&"--read-only".to_owned()));
}

#[test]
fn test_build_run_argv_passes_extra_env_and_args() {
    let env = [("FOO", "bar"), ("X", "y z")];
    let options = DockerShellOptions {
        image: "alpine".to_owned(),
        env: BTreeMap::from(env.map(|(name, value)| (name.to_owned(), value.to_owned()))),
        unsafe_extra_run_args: strings(&["--label", "team=af"]),
        ..DockerShellOptions::new("podman")
    };
    let arguments = run_arguments(&options, "c");
    assert_eq!(arguments[0], "podman");
    let variables: Vec<_> = arguments
        .windows(2)
        .filter(|pair| pair[0] == "-e")
        .collect();
    assert_eq!(variables, [["-e", "FOO=bar"], ["-e", "X=y z"]]);
    assert_eq!(after(&arguments, "--label"), "team=af");
    assert!(position(&arguments, "team=af") < position(&arguments, "alpine"));
    assert_last(&arguments, "--label");
}

#[test]
fn test_build_exec_argv_interactive() {
    let arguments = exec_arguments("docker", "c", "bash", Input::Session);
    let expected = ["docker", "exec", "-i", "c", "bash", "--noprofile", "--norc"];
    assert_eq!(arguments, expected);
}

#[test]
fn test_build_exec_argv_non_interactive_appends_dash_c() {
    let arguments = exec_arguments("docker", "c", "bash", Input::Argument);
    assert_eq!(arguments, ["docker", "exec", "-i", "c", "bash", "-c"]);
}
