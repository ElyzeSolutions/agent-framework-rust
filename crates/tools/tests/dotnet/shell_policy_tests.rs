use agent_framework_tools::shell::{ShellPolicy, ShellRequest};

#[test]
fn evaluate_normal_patterns_still_decide_as_before() {
    let policy = ShellPolicy::new().with_denylist([r"^ssh\b"]).unwrap();
    let policy = policy.with_allowlist([r"^ls\b", r"^ssh\b"]).unwrap();
    let is_denied = |command: &str| {
        let decision = policy.evaluate(&ShellRequest::new(command));
        decision.reason().is_some()
    };
    assert!(is_denied("ssh host"));
    assert!(!is_denied("ls -la"));
    assert!(is_denied("cat /etc/passwd"));
}
