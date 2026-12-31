use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_tools::shell::{
    ShellEnvironment, ShellEnvironmentOptions, ShellEnvironmentProvider, ShellError, ShellExecutor,
    ShellFamily, ShellResult, default_instructions,
};

use crate::executors::{Scripted, asking, ended, instructions, said};

/// Each probe answers with the next number.
fn counting() -> Arc<Scripted> {
    let mut count = 0;
    Scripted::new(move |_| {
        count += 1;
        Ok(said(
            &format!("VERSION={count}.0\nCWD=/folder/{count}\n"),
            "",
        ))
    })
}

#[test]
fn default_instructions_formatter_posix_contains_posix_idioms() {
    let text = default_instructions(&ShellEnvironment {
        family: ShellFamily::Posix,
        os_description: "Ubuntu 22.04".to_owned(),
        shell_version: Some("5.2".to_owned()),
        working_directory: "/home/user/repo".to_owned(),
        tool_versions: vec![("git".to_owned(), Some("git 2.43".to_owned()))],
    });
    let expected = "## Shell environment
You are operating a POSIX shell 5.2 session on Ubuntu 22.04.
Use POSIX shell idioms (bash/sh).
- Set environment variables for the next command with `export NAME=value`.
- Reference environment variables as `$NAME` or `${NAME}`.
- Paths use `/` separators.
Working directory: /home/user/repo
Available CLIs: git (git 2.43)";
    assert_eq!(text, expected);
}

#[tokio::test]
async fn provide_ai_context_with_incomplete_metadata_omits_unavailable_details_async() {
    for (family, version, name) in [
        (ShellFamily::PowerShell, "", "PowerShell"),
        (ShellFamily::Posix, "unknown", "POSIX shell"),
    ] {
        let executor = Scripted::new(move |command| {
            Ok(if command.contains("--version") {
                said(" \r\n", "")
            } else {
                let text = format!("Starting discovery\r\nVERSION={version}\r\n");
                said(&text, "")
            })
        });
        let options = ShellEnvironmentOptions {
            family: Some(family),
            ..asking(&["example-cli"])
        };
        let provider = ShellEnvironmentProvider::new(executor, options);
        let text = instructions(&provider).await.unwrap();
        let environment = provider.current().unwrap();
        assert_eq!(environment.shell_version, None);
        assert_eq!(environment.working_directory, "");
        assert_eq!(environment.tool_version("example-cli"), None);
        // The shell did not say its system, so it is the one of this program.
        let system = &environment.os_description;
        assert_ne!(system, "");
        assert!(text.contains(&format!("{name} session on {system}.")));
        assert!(text.contains("Not installed: example-cli"));
        assert!(!text.contains("Working directory:"));
        assert!(!text.contains("Available CLIs:"));
    }
}

#[tokio::test]
async fn provide_ai_context_custom_formatter_uses_cached_metadata_until_refresh_async() {
    let executor = counting();
    let options = ShellEnvironmentOptions {
        formatter: Some(Arc::new(|environment| {
            format!("Workspace: {}", environment.working_directory)
        })),
        ..asking(&[])
    };
    let provider = ShellEnvironmentProvider::new(Arc::<Scripted>::clone(&executor), options);
    let first = instructions(&provider).await.unwrap();
    let second = instructions(&provider).await.unwrap();
    provider.refresh().await.unwrap();
    let third = instructions(&provider).await.unwrap();
    assert_eq!(first, "Workspace: /folder/1");
    assert_eq!(second, first);
    assert_eq!(third, "Workspace: /folder/2");
    assert_eq!(executor.commands().len(), 2);
}

#[tokio::test]
async fn refresh_async_recomputes_snapshot_async() {
    let provider = ShellEnvironmentProvider::new(counting(), asking(&[]));
    let first = provider.refresh().await.unwrap();
    assert_eq!(first.working_directory, "/folder/1");
    let second = provider.refresh().await.unwrap();
    assert_eq!(second.working_directory, "/folder/2");
    assert_eq!(second.shell_version.as_deref(), Some("2.0"));
}

#[tokio::test]
async fn refresh_async_re_probes_each_call_async() {
    let executor = Scripted::new(|command| {
        Ok(if command.contains("--version") {
            ended(127)
        } else {
            said("VERSION=1\n", "")
        })
    });
    let shell = Arc::<Scripted>::clone(&executor);
    let provider = ShellEnvironmentProvider::new(shell, asking(&["git"]));
    provider.refresh().await.unwrap();
    assert_eq!(executor.commands().len(), 2);
    provider.refresh().await.unwrap();
    assert_eq!(executor.commands().len(), 4);
}

/// The first command never ends.
#[derive(Default)]
struct Stuck(AtomicU32);

impl ShellExecutor for Stuck {
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn run<'a>(
        &'a self,
        _: &'a str,
        _: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>> {
        Box::pin(async {
            if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
                std::future::pending::<()>().await;
            }
            Ok(said("VERSION=3.0\nCWD=/x\n", ""))
        })
    }
}

const SHORT: Duration = Duration::from_millis(20);

#[tokio::test]
async fn refresh_async_caller_cancellation_propagates_async() {
    let provider = ShellEnvironmentProvider::new(Arc::new(Stuck::default()), asking(&[]));
    tokio::time::timeout(SHORT, provider.refresh())
        .await
        .unwrap_err();
    assert_eq!(provider.current(), None);
}

#[tokio::test]
async fn provide_ai_context_async_first_call_cancelled_next_call_succeeds_async() {
    let provider = ShellEnvironmentProvider::new(Arc::new(Stuck::default()), asking(&[]));
    let first = tokio::time::timeout(SHORT, instructions(&provider));
    assert!(first.await.is_err());
    let text = instructions(&provider).await.unwrap();
    assert!(text.contains("POSIX shell 3.0"), "{text}");
}

#[cfg(unix)]
mod real {
    use agent_framework_tools::shell::parts::{ThisHost, find_executable};
    use agent_framework_tools::shell::{LocalShellOptions, LocalShellTool, ShellMode};

    use super::*;

    fn provider(shell: Option<&str>, tools: &[&str]) -> ShellEnvironmentProvider {
        let tool = LocalShellTool::new(LocalShellOptions {
            mode: ShellMode::Stateless,
            shell: shell.map(Into::into),
            ..LocalShellOptions::default()
        });
        let options = ShellEnvironmentOptions {
            family: None,
            ..asking(tools)
        };
        ShellEnvironmentProvider::new(Arc::new(tool.unwrap()), options)
    }

    fn here() -> String {
        std::env::current_dir()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    #[ignore = "needs PowerShell"]
    async fn refresh_async_on_power_shell_host_reports_power_shell_async() {
        let shell = find_executable("pwsh", &ThisHost).expect("this test needs PowerShell");
        let provider = provider(Some(&shell), &[]);
        let environment = provider.refresh().await.unwrap();
        assert_eq!(environment.family, ShellFamily::PowerShell);
        assert_eq!(environment.working_directory, here());
        assert!(environment.shell_version.is_some());
    }

    #[tokio::test]
    async fn refresh_async_on_posix_host_reports_posix_async() {
        let provider = provider(None, &[]);
        let environment = provider.refresh().await.unwrap();
        assert_eq!(environment.family, ShellFamily::Posix);
        assert_eq!(environment.working_directory, here());
        let system = if cfg!(target_os = "macos") {
            "Darwin "
        } else {
            "Linux "
        };
        assert!(environment.os_description.starts_with(system));
    }

    #[tokio::test]
    async fn refresh_async_missing_tool_recorded_as_null_async() {
        let tool = "definitely-not-a-real-binary-xyz123";
        let environment = provider(None, &[tool]).refresh().await.unwrap();
        assert_eq!(environment.tool_versions, [(tool.to_owned(), None)]);
    }
}
