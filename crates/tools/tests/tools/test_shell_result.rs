use std::time::Duration;

use agent_framework_tools::shell::ShellResult;

fn result(stdout: &str, stderr: &str, exit_code: i32) -> ShellResult {
    ShellResult {
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
        exit_code,
        duration: Duration::from_millis(1),
        truncated: false,
        timed_out: false,
    }
}

fn truncated(stdout: &str, stderr: &str, exit_code: i32) -> String {
    let mut result = result(stdout, stderr, exit_code);
    result.truncated = true;
    result.format_for_model()
}

#[test]
fn test_format_stdout_only() {
    assert_eq!(
        result("hello", "", 0).format_for_model(),
        "hello\nexit_code: 0"
    );
}

#[test]
fn test_format_stdout_truncated_appends_marker() {
    let text = truncated("part", "", 0);
    assert!(text.contains("[output truncated]"));
    assert!(text.starts_with("part"));
}

#[test]
fn test_format_stderr_only_truncated_marker() {
    let text = truncated("", "boom", 1);
    assert!(text.contains("[output truncated]"));
    assert!(text.contains("stderr: boom"));
}

#[test]
fn test_format_truncated_with_empty_streams() {
    let text = truncated("", "", 0);
    assert!(text.contains("[output truncated]"));
    assert!(text.contains("exit_code: 0"));
}

#[test]
fn test_format_stderr_prefixed() {
    let text = result("", "boom", 1).format_for_model();
    assert!(text.contains("stderr: boom"));
    assert!(text.contains("exit_code: 1"));
}

#[test]
fn test_format_timed_out_marker() {
    let mut result = result("", "", 124);
    result.timed_out = true;
    let text = result.format_for_model();
    assert!(text.contains("[command timed out]"));
    assert!(text.contains("exit_code: 124"));
}

#[test]
fn test_format_empty_streams_still_reports_exit_code() {
    assert_eq!(result("", "", 0).format_for_model(), "exit_code: 0");
}

#[test]
fn test_format_combines_all_signals_in_order() {
    let mut result = result("out", "err", 2);
    result.truncated = true;
    result.timed_out = true;
    let text = result.format_for_model();
    let lines: Vec<&str> = text.split('\n').collect();
    let expected = [
        "out",
        "stderr: err",
        "[output truncated]",
        "[command timed out]",
        "exit_code: 2",
    ];
    assert_eq!(lines, expected);
}
