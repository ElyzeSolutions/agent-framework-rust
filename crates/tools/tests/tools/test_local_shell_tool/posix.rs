use std::os::unix::fs::PermissionsExt;

use tempfile::tempdir;

use super::*;

const ALL: [&str; 3] = ["/bin/sh", "/bin/bash", "/bin/zsh"];

async fn is_healthy(session: &ShellSession) {
    let result = ask(session, "printf alive").await;
    assert_eq!((&*result.stdout, result.exit_code), ("alive", 0));
}

#[tokio::test]
async fn test_posix_shell_starts_with_errexit_enabled() {
    for shell in shells(&ALL) {
        let result = ask(&session(&[shell, "-e"]), "printf ready").await;
        assert_eq!((&*result.stdout, result.exit_code), ("ready", 0), "{shell}");
    }
}

#[tokio::test]
async fn test_posix_malformed_command_reports_syntax_error() {
    // Programs with the names of parts of the shell must not get the command.
    let folder = tempdir().unwrap();
    for name in ["builtin", "eval"] {
        let path = folder.path().join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", text(folder.path()), std::env::var("PATH").unwrap());
    let mut variables: agent_framework_tools::shell::parts::Variables =
        std::env::vars_os().collect();
    variables.insert("PATH".into(), path.into());
    variables.insert("ZSH_VERSION".into(), "5.9".into());
    for shell in shells(&ALL) {
        for command in ["printf one; }; printf two", "printf one; echo 'unclosed"] {
            let options = SessionOptions {
                variables: Some(variables.clone()),
                ..SessionOptions::default()
            };
            let session = ShellSession::new(strings(&[shell]), options).unwrap();
            session.start().await.unwrap();
            let id = session.process_id().await;
            let result = ask(&session, command).await;
            assert_eq!(result.stdout, "", "{shell}");
            assert_ne!(result.exit_code, 0, "{shell}");
            is_healthy(&session).await;
            assert_eq!(session.process_id().await, id);
        }
    }
}

#[tokio::test]
async fn test_posix_unterminated_heredoc_stays_within_command() {
    for shell in shells(&ALL) {
        let session = session(&[shell]);
        session.start().await.unwrap();
        let id = session.process_id().await;
        let result = ask(&session, "cat <<EOF\nhello").await;
        assert_eq!((&*result.stdout, result.exit_code), ("hello", 0), "{shell}");
        is_healthy(&session).await;
        assert_eq!(session.process_id().await, id);
    }
}

#[tokio::test]
async fn test_posix_xtrace_does_not_trace_command_text() {
    for shell in shells(&ALL) {
        let session = session(&[shell]);
        ask(&session, "set -x").await;
        let traced = ask(&session, ": TRACED_MARKER").await;
        assert!(traced.stderr.contains("TRACED_MARKER"), "{shell}");
        assert_ne!(ask(&session, "}").await.exit_code, 0);
        let traced = ask(&session, ": STILL_TRACED_MARKER").await;
        assert!(traced.stderr.contains("STILL_TRACED_MARKER"), "{shell}");
        let hidden = ask(&session, "set +x; : HIDDEN_MARKER").await;
        assert!(!hidden.stderr.contains("HIDDEN_MARKER"), "{shell}");
        let after = ask(&session, ": UNTRACED_MARKER").await;
        assert!(!after.stderr.contains("UNTRACED_MARKER"), "{shell}");
    }
}

async fn assert_not_shadowed(name: &str) {
    for shell in shells(&["/bin/bash", "/bin/zsh"]) {
        let session = session(&[shell]);
        let define = format!(r#"{name}() {{ printf "SHADOWED\n" >&2; return 0; }}"#);
        assert_eq!(ask(&session, &define).await.exit_code, 0);
        let result = ask(&session, "false").await;
        assert!(!result.stderr.contains("SHADOWED"), "{shell}");
        assert_eq!(result.exit_code, 1, "{shell}");
        is_healthy(&session).await;
    }
}

#[tokio::test]
async fn test_posix_user_defined_eval_function_does_not_shadow_dispatch() {
    assert_not_shadowed("eval").await;
}

#[tokio::test]
async fn test_posix_user_defined_builtin_function_does_not_shadow_dispatch() {
    assert_not_shadowed("builtin").await;
}

#[tokio::test]
async fn test_posix_user_defined_command_function_is_reported_and_removed() {
    for shell in shells(&ALL) {
        let session = session(&[shell]);
        session.start().await.unwrap();
        let id = session.process_id().await;
        let define = ask(&session, "command() { return 0; }").await;
        assert_eq!(define.exit_code, 0);
        let skipped = ask(&session, "printf skipped").await;
        assert_eq!((&*skipped.stdout, skipped.exit_code), ("", 1), "{shell}");
        assert!(
            skipped
                .stderr
                .contains("removed shell function \"command\""),
            "{shell}"
        );
        assert_eq!(ask(&session, "false").await.exit_code, 1);
        is_healthy(&session).await;
        assert_eq!(session.process_id().await, id);
    }
}

#[tokio::test]
async fn test_posix_command_alias_does_not_intercept_dispatch() {
    for shell in shells(&ALL) {
        let session = session(&[shell]);
        let mut setup = "alias command=':'".to_owned();
        if shell == "/bin/bash" {
            setup = format!("shopt -s expand_aliases; {setup}");
        }
        assert_eq!(ask(&session, &setup).await.exit_code, 0);
        let result = ask(&session, "printf reached").await;
        assert_eq!(
            (&*result.stdout, result.exit_code),
            ("reached", 0),
            "{shell}"
        );
        let alias = ask(&session, "alias command").await;
        assert!(alias.stdout.contains(':'), "{shell}");
        is_healthy(&session).await;
    }
}

#[tokio::test]
async fn test_posix_bash_err_trap_remains_active_for_eval_command() {
    let session = session(&["/bin/bash"]);
    let setup = ask(&session, "trap 'printf ERR_MARKER >&2' ERR").await;
    assert_eq!(setup.exit_code, 0);
    let failed = ask(&session, "false").await;
    assert_eq!(failed.exit_code, 1);
    assert!(failed.stderr.contains("ERR_MARKER"));
    is_healthy(&session).await;
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[tokio::test]
async fn test_posix_wrapper_runs_builtins_when_shell_cannot_fork() {
    // The system does not hold root to the limit.
    if is_root() {
        return;
    }
    for shell in shells(&ALL) {
        let session = session(&[shell]);
        session.start().await.unwrap();
        let id = session.process_id().await;
        // dash has another letter for the same limit.
        let limit = ask(&session, "ulimit -u 1 2>/dev/null || ulimit -p 1").await;
        assert_eq!(limit.exit_code, 0, "{shell}");
        let no_fork = ask(&session, "retained=kept; printf '%s' \"$retained\"").await;
        assert_eq!(
            (&*no_fork.stdout, no_fork.exit_code),
            ("kept", 0),
            "{shell}"
        );
        assert!(!no_fork.timed_out);
        let again = ask(&session, "printf '%s' \"$retained\"").await;
        assert_eq!((&*again.stdout, again.exit_code), ("kept", 0), "{shell}");
        assert_eq!(ask(&session, "false").await.exit_code, 1);
        assert_eq!(session.process_id().await, id);
    }
}

#[tokio::test]
async fn test_zsh_type_probe_fails_closed_when_shell_cannot_fork() {
    let [zsh] = *shells(&["/bin/zsh"]) else {
        return;
    };
    if is_root() {
        return;
    }
    let start = format!("ulimit -u 1; exec {zsh} -f");
    let session = session(&["/bin/bash", "-c", &start]);
    let error = session.start().await.unwrap_err().to_string();
    assert!(
        error.contains("detect the persistent shell type"),
        "{error}"
    );
    assert_eq!(session.process_id().await, None);
    session.close().await;
}

#[tokio::test]
async fn test_zsh_bypasses_shadowed_eval_and_preserves_options() {
    let [zsh] = *shells(&["/bin/zsh"]) else {
        return;
    };
    for (flag, expected) in [("+", 1), ("-", 0)] {
        let session = session(&[zsh, "-f"]);
        session.start().await.unwrap();
        let id = session.process_id().await;
        let setup = format!(
            "set {flag}o POSIX_BUILTINS; eval() {{ return 0; }}; builtin() {{ return 0; }}; retained=kept"
        );
        assert_eq!(ask(&session, &setup).await.exit_code, 0);
        // Without a terminal `[ -t ]` is false in zsh and true with the option.
        let probe = r#"repeat 2 { printf "%s\n" "$retained"; }; [ -t ]"#;
        let result = ask(&session, probe).await;
        assert_eq!(
            (&*result.stdout, result.exit_code),
            ("kept\nkept", expected)
        );
        let malformed = ask(&session, "printf skipped; }").await;
        assert_ne!(malformed.exit_code, 0);
        assert_eq!(malformed.stdout, "");
        let result = ask(&session, probe).await;
        assert_eq!(
            (&*result.stdout, result.exit_code),
            ("kept\nkept", expected)
        );
        assert_eq!(session.process_id().await, id);
    }
}
