use agent_framework_tools::shell::DockerShellOptions;

#[test]
fn is_root_depends_on_uid_not_gid() {
    for (user, expected) in [
        ("ROOT:1000", true),
        ("0:1000", true),
        ("0", true),
        ("1000:0", false),
        ("nobody:1000", false),
    ] {
        let options = DockerShellOptions {
            user: user.to_owned(),
            ..DockerShellOptions::new("/usr/bin/docker")
        };
        assert_eq!(options.runs_as_root(), expected, "{user}");
    }
}
