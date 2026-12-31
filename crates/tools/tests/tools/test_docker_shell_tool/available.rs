use agent_framework_tools::shell::is_docker_available;

use super::*;

#[tokio::test]
async fn test_is_docker_available_runs_the_given_runtime() {
    let docker = Docker::new();
    assert!(is_docker_available(&docker.binary()).await);
    let expected = strings(&["version", "--format", "{{.Server.Version}}"]);
    assert_eq!(docker.calls(), [expected]);
    docker.set("fail-version", "no daemon");
    assert!(!is_docker_available(&docker.binary()).await);
}

/// The tests run in the folder of the crate, so this relative path is a program that is there.
#[tokio::test]
async fn test_is_docker_available_is_false_for_a_short_name_or_relative_path() {
    let program = "tests/tools/docker.sh";
    assert!(std::path::Path::new(program).is_file());
    for binary in ["docker", "docker.exe", "./docker.exe", program] {
        assert!(!is_docker_available(binary).await, "{binary}");
    }
}

#[tokio::test]
async fn test_is_docker_available_is_false_when_the_runtime_does_not_exist() {
    let docker = Docker::new();
    let missing = docker.file("docker.exe");
    assert!(!is_docker_available(missing.to_str().unwrap()).await);
    assert_eq!(docker.calls().len(), 0);
}
