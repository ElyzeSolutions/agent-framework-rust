use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{BoxFuture, ContextProvider};
use agent_framework_tools::shell::{
    ShellEnvironment, ShellEnvironmentOptions, ShellEnvironmentProvider, ShellError, ShellExecutor,
    ShellFamily, ShellResult, default_instructions,
};
use tokio::sync::Notify;

use crate::executors::{Scripted, asking, ended, instructions, said};

const SHELL: (&str, &str) = ("echo", "VERSION=5\nCWD=/r\n");

/// Answers with the first pair whose text is in the command. Without one the program is not there.
fn scripted(pairs: &'static [(&str, &str)]) -> Arc<Scripted> {
    Scripted::new(|command| {
        let pair = pairs.iter().find(|(text, _)| command.contains(text));
        Ok(pair.map_or_else(|| ended(127), |(_, stdout)| said(stdout, "")))
    })
}

#[tokio::test]
async fn test_probe_collects_shell_version_cwd_and_tools() {
    let executor = scripted(&[
        ("echo", "VERSION=5.2.21\nCWD=/repo\n"),
        ("git --version", "git version 2.40.0\n"),
        ("node --version", "v20.11.1\n"),
    ]);
    let options = asking(&["git", "node", "missing-tool"]);
    let provider = ShellEnvironmentProvider::new(executor, options);
    let environment = provider.refresh().await.unwrap();
    assert_eq!(environment.family, ShellFamily::Posix);
    assert_eq!(environment.shell_version.as_deref(), Some("5.2.21"));
    assert_eq!(environment.working_directory, "/repo");
    let version = |tool| environment.tool_version(tool);
    assert_eq!(version("git"), Some("git version 2.40.0"));
    assert_eq!(version("node"), Some("v20.11.1"));
    assert_eq!(version("missing-tool"), None);
    assert_eq!(environment.tool_versions.len(), 3);
}

#[tokio::test]
async fn test_probe_falls_back_to_stderr_for_version_when_stdout_empty() {
    let executor = Scripted::new(|command| {
        Ok(if command.contains("java --version") {
            said("", "openjdk 21 2024-09-17\n")
        } else {
            said("VERSION=unknown\nCWD=/x\n", "")
        })
    });
    let provider = ShellEnvironmentProvider::new(executor, asking(&["java"]));
    let environment = provider.refresh().await.unwrap();
    let version = environment.tool_version("java");
    assert_eq!(version, Some("openjdk 21 2024-09-17"));
    assert_eq!(environment.shell_version, None);
}

/// Holds the time as an executor must.
struct Slow;

impl ShellExecutor for Slow {
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn run<'a>(
        &'a self,
        command: &'a str,
        timeout: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>> {
        Box::pin(async move {
            if command.starts_with("echo") {
                return Ok(said("VERSION=5.0\nCWD=/r\n", ""));
            }
            tokio::time::sleep(timeout.unwrap()).await;
            Ok(ShellResult {
                timed_out: true,
                ..said("half a version", "")
            })
        })
    }
}

#[tokio::test]
async fn test_probe_timeout_yields_none_field_not_exception() {
    let options = ShellEnvironmentOptions {
        timeout: Duration::from_millis(50),
        ..asking(&["git"])
    };
    let provider = ShellEnvironmentProvider::new(Arc::new(Slow), options);
    let environment = provider.refresh().await.unwrap();
    assert_eq!(environment.tool_versions, [("git".to_owned(), None)]);
}

#[tokio::test]
async fn test_probe_swallows_expected_executor_failures() {
    let executor = Scripted::new(|command| match command {
        "git --version" => Err(ShellError::Rejected("blocked".to_owned())),
        "node --version" => Err(ShellError::Execution("spawn failed".to_owned())),
        "slow --version" => Err(ShellError::Timeout("too slow".to_owned())),
        _ => Ok(said(SHELL.1, "")),
    });
    let provider = ShellEnvironmentProvider::new(executor, asking(&["git", "node", "slow"]));
    let environment = provider.refresh().await.unwrap();
    let expected = ["git", "node", "slow"].map(|tool| (tool.to_owned(), None));
    assert_eq!(environment.tool_versions, expected);
}

#[tokio::test]
async fn test_unexpected_exception_propagates() {
    let executor = Scripted::new(|_| Err(ShellError::Session("kaboom".to_owned())));
    let provider = ShellEnvironmentProvider::new(executor, asking(&[]));
    let error = provider.refresh().await.unwrap_err();
    assert_eq!(error.to_string(), "kaboom");
    let error = instructions(&provider).await.unwrap_err();
    assert!(error.to_string().contains("kaboom"), "{error}");
}

#[tokio::test]
async fn test_invalid_tool_name_is_rejected_before_probing() {
    let executor = scripted(&[SHELL]);
    let options = asking(&["git; rm -rf /", "good", "", "git\n"]);
    let provider = ShellEnvironmentProvider::new(Arc::<Scripted>::clone(&executor), options);
    let environment = provider.refresh().await.unwrap();
    assert_eq!(environment.tool_version("git; rm -rf /"), None);
    let commands = executor.commands();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[1], "good --version");
}

#[tokio::test]
async fn test_duplicate_tools_are_deduplicated_case_insensitively() {
    let executor = scripted(&[SHELL, ("git --version", "git version 2\n")]);
    let provider = ShellEnvironmentProvider::new(executor, asking(&["git", "GIT", "Git"]));
    let environment = provider.refresh().await.unwrap();
    let git = ("git".to_owned(), Some("git version 2".to_owned()));
    assert_eq!(environment.tool_versions, [git]);
}

#[tokio::test]
async fn test_failed_probe_does_not_poison_subsequent_calls() {
    let mut calls = 0;
    let executor = Scripted::new(move |_| {
        calls += 1;
        if calls == 1 {
            return Err(ShellError::Session("transient".to_owned()));
        }
        Ok(said(SHELL.1, ""))
    });
    let provider = ShellEnvironmentProvider::new(executor, asking(&[]));
    provider.environment().await.unwrap_err();
    assert_eq!(provider.current(), None);
    let environment = provider.environment().await.unwrap();
    assert_eq!(environment.shell_version.as_deref(), Some("5"));
}

struct Gate {
    inner: Arc<Scripted>,
    started: Notify,
    open: Notify,
}

impl ShellExecutor for Gate {
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        self.inner.start()
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        self.inner.close()
    }

    fn run<'a>(
        &'a self,
        command: &'a str,
        timeout: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>> {
        Box::pin(async move {
            self.started.notify_one();
            self.open.notified().await;
            self.inner.run(command, timeout).await
        })
    }
}

#[tokio::test]
async fn test_concurrent_first_callers_share_a_single_probe() {
    let gate = Arc::new(Gate {
        inner: scripted(&[SHELL]),
        started: Notify::new(),
        open: Notify::new(),
    });
    let provider = ShellEnvironmentProvider::new(Arc::<Gate>::clone(&gate), asking(&[]));
    let open = async {
        gate.started.notified().await;
        gate.open.notify_one();
    };
    let (first, second, ()) = tokio::join!(provider.environment(), provider.environment(), open);
    assert!(Arc::ptr_eq(&first.unwrap(), &second.unwrap()));
    assert_eq!(gate.inner.commands().len(), 1);
}

#[tokio::test]
async fn test_before_run_extends_instructions() {
    let executor = scripted(&[
        ("echo", "VERSION=5.2.21\nCWD=/repo\nOS=Linux 6.1 x86_64\n"),
        ("git --version", "git version 2.40.0\n"),
    ]);
    let provider = ShellEnvironmentProvider::new(executor, asking(&["git"]));
    assert_eq!(provider.id(), "shell_environment");
    let text = instructions(&provider).await.unwrap();
    let expected = "You are operating a POSIX shell 5.2.21 session on Linux 6.1 x86_64.";
    assert!(text.contains(expected), "{text}");
    assert!(text.contains("\nWorking directory: /repo\n"), "{text}");
    let expected = "\nAvailable CLIs: git (git version 2.40.0)";
    assert!(text.ends_with(expected), "{text}");
}

#[test]
fn test_default_formatter_powershell_block_uses_pwsh_idioms() {
    let text = default_instructions(&ShellEnvironment {
        family: ShellFamily::PowerShell,
        os_description: "Windows 11".to_owned(),
        shell_version: Some("7.4.0".to_owned()),
        working_directory: r"C:\repo".to_owned(),
        tool_versions: vec![
            ("git".to_owned(), Some("2.40".to_owned())),
            ("rust".to_owned(), None),
        ],
    });
    let expected = r"## Shell environment
You are operating a PowerShell 7.4.0 session on Windows 11.
Use PowerShell idioms, NOT bash:
- Set environment variables with `$env:NAME = 'value'` (NOT `NAME=value`).
- Change directory with `Set-Location` or `cd`. Paths use `\` separators.
- Reference environment variables as `$env:NAME` (NOT `$NAME`).
- The system temp directory is `[System.IO.Path]::GetTempPath()` (NOT `/tmp`).
- Pipe to `Out-Null` to suppress output (NOT `> /dev/null`).
Working directory: C:\repo
Available CLIs: git (2.40)
Not installed: rust";
    assert_eq!(text, expected);
}

#[tokio::test]
async fn test_custom_formatter_is_used_when_provided() {
    let executor = Scripted::new(|command| {
        Ok(if command.starts_with("echo") {
            said(SHELL.1, "")
        } else {
            ended(127)
        })
    });
    let options = ShellEnvironmentOptions {
        formatter: Some(Arc::new(|environment| {
            format!("FAMILY={:?}", environment.family)
        })),
        ..asking(&[])
    };
    let provider = ShellEnvironmentProvider::new(executor, options);
    assert_eq!(instructions(&provider).await.unwrap(), "FAMILY=Posix");
}
