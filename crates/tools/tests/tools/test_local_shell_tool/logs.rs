use agent_framework_testkit::in_another_process;
use agent_framework_tools::shell::{OutputLimits, ShellDecision, ShellPolicy};
use tempfile::tempdir;

use super::*;
use crate::records::Records;

#[tokio::test]
async fn test_shell_logging_records_policy_and_success_without_command() {
    let records = Records::start();
    run(&tool(stateless()), "echo secret-text").await;
    let policy = records.of("shell.policy");
    assert_eq!(policy.len(), 1);
    assert_eq!(policy[0]["policy_decision"], "allow");
    assert_eq!(policy[0]["level"], "INFO");
    assert!(!policy[0].contains_key("denial_reason"));
    let execution = records.execution();
    assert_eq!(execution["outcome"], "success");
    assert_eq!(execution["exit_code"], "0");
    assert_eq!(execution["timed_out"], "false");
    assert!(!execution.contains_key("error_type"));
    assert_eq!(
        execution["workdir"],
        text(&std::env::current_dir().unwrap())
    );
    assert!(!format!("{:?}", records.all()).contains("secret-text"));
}

#[tokio::test]
async fn test_shell_logging_records_denial_without_reason_text() {
    let command = "private-command-text";
    let custom = |request: &agent_framework_tools::shell::ShellRequest| {
        Some(ShellDecision::Deny(request.command.clone()))
    };
    for policy in [
        ShellPolicy::new().with_custom(custom),
        ShellPolicy::new().with_denylist([command]).unwrap(),
    ] {
        let records = Records::start();
        let tool = tool(LocalShellOptions {
            policy,
            ..stateless()
        });
        let error = tool.run(command, None).await.unwrap_err().to_string();
        assert!(error.contains(command), "{error}");
        let lines = records.of("shell.policy");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["policy_decision"], "deny");
        assert_eq!(lines[0]["denial_reason"], "policy_denied");
        assert!(!format!("{:?}", records.all()).contains(command));
        assert_eq!(records.of("shell.execution").len(), 0);
    }
}

#[tokio::test]
async fn test_shell_logging_records_non_zero_exit_and_stateless_workdir() {
    let records = Records::start();
    let folder = tempdir().unwrap();
    let tool = tool(LocalShellOptions {
        workdir: Some(folder.path().to_owned()),
        ..stateless()
    });
    assert_eq!(run(&tool, "exit 3").await.exit_code, 3);
    let execution = records.execution();
    assert_eq!(execution["outcome"], "failure");
    assert_eq!(execution["exit_code"], "3");
    assert_eq!(execution["workdir"], real(folder.path()));
}

#[tokio::test]
async fn test_shell_logging_resolves_stateless_workdir_before_parent_segments() {
    let records = Records::start();
    let folder = tempdir().unwrap();
    let actual = folder.path().join("actual");
    std::fs::create_dir_all(actual.join("child")).unwrap();
    let link = folder.path().join("link");
    std::os::unix::fs::symlink(actual.join("child"), &link).unwrap();
    let tool = tool(LocalShellOptions {
        workdir: Some(link.join("..")),
        ..stateless()
    });
    let result = run(&tool, "pwd -P").await;
    assert_eq!(result.stdout.trim(), real(&actual));
    assert_eq!(records.execution()["workdir"], real(&actual));
}

#[tokio::test]
async fn test_shell_logging_records_timeout() {
    let records = Records::start();
    let result = tool(stateless())
        .run("sleep 30", Some(Duration::from_millis(200)))
        .await;
    assert!(result.unwrap().timed_out);
    let execution = records.execution();
    assert_eq!(
        (&*execution["outcome"], &*execution["timed_out"]),
        ("timeout", "true")
    );
}

#[tokio::test]
async fn test_shell_logging_records_exception_and_reraises_it() {
    let records = Records::start();
    let tool = tool(LocalShellOptions {
        shell: Some("/nonexistent/af-shell".into()),
        ..stateless()
    });
    let error = tool.run("echo hi", None).await.unwrap_err();
    assert!(matches!(error, ShellError::Io { .. }), "{error:?}");
    let execution = records.execution();
    assert_eq!(
        (&*execution["outcome"], &*execution["error_type"]),
        ("exception", "Io")
    );
    assert!(!execution.contains_key("exit_code"));
}

#[tokio::test]
async fn test_shell_logging_records_cancellation_and_propagates_it() {
    let records = Records::start();
    let tool = tool(stateless());
    let run = tool.run("sleep 30", None);
    let stopped = tokio::time::timeout(Duration::from_millis(200), run).await;
    assert!(stopped.is_err());
    let execution = records.execution();
    assert_eq!(execution["outcome"], "cancelled");
    assert!(!execution.contains_key("error_type"));
}

#[tokio::test]
async fn test_shell_logging_reports_persistent_workdir_after_cd() {
    // The model chose the folder, so the log has it only when the process allows private data.
    let test =
        "test_local_shell_tool::logs::test_shell_logging_reports_persistent_workdir_after_cd";
    if !in_another_process(test, &[("ENABLE_SENSITIVE_DATA", "true")]) {
        return;
    }
    for keep_directory in [true, false] {
        let records = Records::start();
        let folder = tempdir().unwrap();
        let sub = folder.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let tool = tool(LocalShellOptions {
            workdir: Some(folder.path().to_owned()),
            keep_directory,
            ..persistent()
        });
        run(&tool, "cd sub").await;
        assert_eq!(run(&tool, "echo hi").await.stdout, "hi");
        let lines = records.of("shell.execution");
        assert_eq!(lines[0]["workdir"], real(folder.path()));
        let expected = if keep_directory {
            real(sub)
        } else {
            real(folder.path())
        };
        assert_eq!(lines[1]["workdir"], expected);
    }
}

#[tokio::test]
async fn test_shell_logging_reports_persistent_workdir_without_configured_workdir() {
    // The model chose the folder, so the log has it only when the process allows private data.
    let test = "test_local_shell_tool::logs::test_shell_logging_reports_persistent_workdir_without_configured_workdir";
    if !in_another_process(test, &[("ENABLE_SENSITIVE_DATA", "true")]) {
        return;
    }
    let records = Records::start();
    let folder = tempdir().unwrap();
    let tool = tool(persistent());
    run(&tool, &format!("cd '{}'", text(folder.path()))).await;
    run(&tool, "echo hi").await;
    let second = &records.of("shell.execution")[1];
    assert_eq!(second["workdir"], real(folder.path()));
}

#[tokio::test]
async fn test_shell_logging_reports_unknown_workdir_when_reset_fails() {
    let records = Records::start();
    let folder = tempdir().unwrap();
    let workdir = folder.path().join("configured");
    let moved = folder.path().join("moved");
    std::fs::create_dir(&workdir).unwrap();
    let tool = tool(LocalShellOptions {
        workdir: Some(workdir.clone()),
        ..persistent()
    });
    tool.start().await.unwrap();
    std::fs::rename(workdir, &moved).unwrap();
    let result = run(&tool, "pwd -P").await;
    // Python runs the command where the shell is, with the exit code 0. See `docs/differences.md`.
    assert_eq!((result.exit_code, &*result.stdout), (1, ""));
    assert_ne!(result.stderr, "");
    assert!(!records.execution().contains_key("workdir"));
}

#[tokio::test]
async fn test_shell_logging_retains_persistent_workdir_on_interruption() {
    for cancelled in [false, true] {
        let records = Records::start();
        let folder = tempdir().unwrap();
        let tool = tool(LocalShellOptions {
            workdir: Some(folder.path().to_owned()),
            keep_directory: true,
            ..persistent()
        });
        tool.start().await.unwrap();
        if cancelled {
            let run = tool.run("echo 1 > started; sleep 30", None);
            let started = folder.path().join("started");
            let started = crate::processes::id_in(&started);
            tokio::select! {
                result = run => panic!("{result:?}"),
                _ = started => {}
            }
        } else {
            // The shell ends and cannot say how the command ended.
            session_error(tool.run("exit 3", None).await);
        }
        let execution = records.execution();
        let expected = if cancelled { "cancelled" } else { "exception" };
        assert_eq!(execution["outcome"], expected);
        assert_eq!(execution["workdir"], real(folder.path()));
    }
}

#[tokio::test]
async fn test_shell_logging_workdir_probe_timeout_returns_timed_out_result() {
    let records = Records::start();
    let tool = tool(persistent());
    tool.start().await.unwrap();
    let result = tool
        .run("echo hi", Some(Duration::from_nanos(1)))
        .await
        .unwrap();
    assert!(result.timed_out);
    assert_eq!(result.exit_code, 124);
    assert_eq!(records.execution()["outcome"], "timeout");
    assert_eq!(run(&tool, "echo hi").await.stdout, "hi");
}

#[tokio::test]
async fn test_shell_logging_workdir_probe_overflow_is_not_a_timeout() {
    let options = SessionOptions {
        probe_limit: 32,
        limits: OutputLimits::default(),
        ..SessionOptions::default()
    };
    let session = ShellSession::new(strings(&["/bin/sh"]), options).unwrap();
    let mut workdir = None;
    let probe = Some("printf '%8192s' overflow; sleep 1");
    let result = session
        .run_with_workdir("echo hi", None, probe, &mut workdir)
        .await
        .unwrap();
    assert_eq!(
        (result.exit_code, result.timed_out, result.truncated),
        (-1, false, true)
    );
    assert_eq!((&*result.stdout, &*result.stderr), ("", ""));
    assert_eq!(workdir, None);
    assert_eq!(ask(&session, "echo hi").await.stdout, "hi");
}

#[tokio::test]
async fn test_shell_logging_workdir_probe_preserves_pwd() {
    // The model chose this folder, so only a program that allows private data has it in the log.
    let test = "test_local_shell_tool::logs::test_shell_logging_workdir_probe_preserves_pwd";
    if !in_another_process(test, &[("ENABLE_SENSITIVE_DATA", "true")]) {
        return;
    }
    let records = Records::start();
    let folder = tempdir().unwrap();
    let actual = folder.path().join("real");
    std::fs::create_dir(&actual).unwrap();
    let link = folder.path().join("link");
    std::os::unix::fs::symlink(&actual, &link).unwrap();
    let tool = tool(LocalShellOptions {
        shell: Some(strings(&["/bin/bash", "--noprofile", "--norc"]).into()),
        ..persistent()
    });
    run(&tool, &format!("set -o posix; cd '{}'", text(&link))).await;
    let result = run(&tool, "printf %s \"$PWD\"").await;
    assert_eq!(result.stdout, text(&link));
    assert_eq!(records.of("shell.execution")[1]["workdir"], real(actual));
}
