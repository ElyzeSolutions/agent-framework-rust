use std::sync::Arc;
use std::time::Duration;

use agent_framework_tools::shell::{
    LocalShellOptions, LocalShellTool, ShellCommand, ShellDecision, ShellFunction, ShellMode,
    ShellPolicy, ShellRequest,
};

use crate::host::{FakeHost, strings};

fn reason(policy: &ShellPolicy, command: &str) -> Option<String> {
    let decision = policy.evaluate(&ShellRequest::new(command));
    decision.reason().map(str::to_owned)
}

fn allow(patterns: &[&str]) -> ShellPolicy {
    let patterns = patterns.iter().copied();
    ShellPolicy::new().with_allowlist(patterns).unwrap()
}

#[test]
fn as_ai_function_default_description_reflects_configured_shell_async() {
    for (program, mode, name, syntax, seconds) in [
        (
            "/tools/pwsh.exe",
            ShellMode::Persistent,
            "Shell: PowerShell",
            "Use PowerShell syntax",
            Some(12),
        ),
        (
            "/tools/cmd.exe",
            ShellMode::Stateless,
            "Shell: cmd.exe",
            "",
            Some(12),
        ),
        (
            "/tools/bash.exe",
            ShellMode::Persistent,
            "Shell: bash",
            "Use POSIX shell syntax",
            None,
        ),
        (
            "/tools/dash.exe",
            ShellMode::Stateless,
            "Shell: POSIX sh",
            "This is a minimal POSIX sh",
            None,
        ),
    ] {
        let mut options = LocalShellOptions {
            shell: Some(ShellCommand::Arguments(strings(&[program]))),
            mode,
            timeout: seconds.map(Duration::from_secs),
            ..LocalShellOptions::default()
        };
        options.limits.stdout = 8192;
        options.limits.stderr = 8192;
        let tool = Arc::new(LocalShellTool::new(options).unwrap());
        let function = tool.as_function(ShellFunction::default());
        assert!(function.spec().needs_approval);
        let text = &function.spec().description;
        let state = match mode {
            ShellMode::Persistent => "persistent session",
            ShellMode::Stateless => "fresh subprocess",
            other => panic!("{other:?} is new"),
        };
        for part in [name, syntax, state, "8192 bytes"] {
            assert!(text.contains(part), "{part} in {text}");
        }
        let has_time = text.contains("Per-call timeout: 12s");
        assert_eq!(has_time, seconds.is_some(), "{text}");
        assert_eq!(text.contains("Per-call timeout:"), seconds.is_some());
    }
}

#[test]
fn policy_deny_list_takes_precedence_over_allow_list() {
    let policy = allow(&["^echo "]).with_denylist(["echo"]).unwrap();
    let reason = reason(&policy, "echo hello").unwrap();
    assert!(reason.contains("denylist"), "{reason}");
}

#[test]
fn policy_broad_deny_list_overrides_specific_allow_list() {
    let policy = allow(&["^git push origin main$"]);
    let policy = policy.with_denylist(["git push"]).unwrap();
    let reason = reason(&policy, "git push origin main").unwrap();
    assert!(reason.contains("denylist"), "{reason}");
}

/// An empty list is a list. Nothing is on it.
#[test]
fn policy_empty_allow_list_denies_everything() {
    assert!(reason(&allow(&[]), "echo hello").is_some());
}

#[test]
fn policy_custom_null_return_leaves_default_allow() {
    let policy = ShellPolicy::new().with_custom(|_| None);
    assert_eq!(reason(&policy, "echo hello"), None);
}

fn is_never_asked(_: &ShellRequest) -> Option<ShellDecision> {
    panic!("the lists already decided")
}

#[test]
fn policy_custom_does_not_run_when_deny_list_matches() {
    let policy = ShellPolicy::new().with_custom(is_never_asked);
    let policy = policy.with_denylist(["echo"]).unwrap();
    assert!(reason(&policy, "echo hello").is_some());
}

#[test]
fn policy_custom_does_not_override_allow_list_denial() {
    let policy = allow(&["^echo "]).with_custom(is_never_asked);
    assert!(reason(&policy, "ls -la").is_some());
}

#[test]
fn default_timeout_is_thirty_seconds() {
    let time = LocalShellOptions::default().timeout;
    assert_eq!(time, Some(Duration::from_secs(30)));
}

#[test]
fn ctor_defaults_to_persistent_mode_async() {
    assert_eq!(LocalShellOptions::default().mode, ShellMode::Persistent);
}

#[test]
fn persistent_mode_rejects_cmd() {
    let cmd = r"C:\Windows\System32\cmd.exe";
    let error = LocalShellTool::new(LocalShellOptions {
        shell: Some(ShellCommand::Arguments(strings(&[cmd]))),
        host: Arc::new(FakeHost::windows(r"C:\Windows\System32", &[cmd])),
        ..LocalShellOptions::default()
    });
    let error = error.unwrap_err().to_string();
    assert!(error.contains("cmd.exe cannot run a session"), "{error}");
}

#[cfg(unix)]
mod commands {
    use agent_framework_tools::shell::{ShellApproval, ShellExecutor, ShellResult};
    use tempfile::tempdir;

    use super::*;

    async fn run(options: LocalShellOptions, command: &str) -> ShellResult {
        let tool = LocalShellTool::new(LocalShellOptions {
            mode: ShellMode::Stateless,
            approval: ShellApproval::NotRequired,
            acknowledge_unsafe: true,
            ..options
        });
        tool.unwrap().run(command, None).await.unwrap()
    }

    #[tokio::test]
    async fn run_async_null_timeout_does_not_time_out_async() {
        let options = LocalShellOptions {
            timeout: None,
            ..LocalShellOptions::default()
        };
        let result = run(options, "echo ok").await;
        assert!(!result.timed_out);
        assert_eq!(result.exit_code, 0);
    }

    #[tokio::test]
    async fn stateless_output_truncation_uses_head_tail_format_async() {
        let mut options = LocalShellOptions::default();
        options.limits.stdout = 2048;
        let command = "for i in $(seq 1 400); do echo \"line-$i-padding-padding-padding\"; done";
        let result = run(options, command).await;
        assert!(result.truncated);
        for part in ["line-1-", "[... truncated ", "line-400-"] {
            assert!(result.stdout.contains(part), "{part}");
        }
    }

    #[tokio::test]
    async fn run_async_stderr_content_is_captured_async() {
        let result = run(LocalShellOptions::default(), "echo err-from-shell 1>&2").await;
        assert_eq!(result.stderr, "err-from-shell\n");
        assert_eq!(result.stdout, "");
    }

    #[tokio::test]
    async fn persistent_disable_working_directory_reset_on_each_call_allows_cd_to_leak_async() {
        let folder = tempdir().unwrap();
        std::fs::create_dir(folder.path().join("inner")).unwrap();
        let tool = LocalShellTool::new(LocalShellOptions {
            workdir: Some(folder.path().to_owned()),
            keep_directory: true,
            ..LocalShellOptions::default()
        });
        let tool = tool.unwrap();
        tool.run("cd inner", None).await.unwrap();
        let result = tool.run("pwd", None).await.unwrap();
        assert!(result.stdout.ends_with("/inner"), "{result:?}");
    }
}
