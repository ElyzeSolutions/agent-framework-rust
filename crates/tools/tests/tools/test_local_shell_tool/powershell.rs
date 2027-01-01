//! PowerShell runs on Linux and macOS too. These tests need it, and the build machines do not have it. To run them where it is installed:
//! `cargo test -p agent-framework-rust-tools --test tools -- --ignored powershell`.

use agent_framework_tools::shell::parts::{ThisHost, find_executable};
use tempfile::tempdir;

use super::*;

fn powershell(options: LocalShellOptions) -> Arc<LocalShellTool> {
    let shell = find_executable("pwsh", &ThisHost).expect("this test needs PowerShell");
    let options_of_shell = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "-"];
    let mut shell = vec![shell];
    shell.extend(strings(&options_of_shell));
    tool(LocalShellOptions {
        shell: Some(shell.into()),
        ..options
    })
}

/// Outside Windows it writes these controls before each command.
fn visible(text: &str) -> String {
    let text = text.replace("\u{1b}[?1h", "").replace("\u{1b}[?1l", "");
    text.trim().to_owned()
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_powershell_propagates_cmdlet_error() {
    let tool = powershell(persistent());
    let result = run(&tool, "Get-Item /this/path/does/not/exist/for/af").await;
    assert_ne!(result.exit_code, 0);
    assert_ne!(result.stderr, "");
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_powershell_does_not_inherit_previous_exit_code() {
    let tool = powershell(persistent());
    assert_eq!(run(&tool, "& /bin/sh -c 'exit 3'").await.exit_code, 3);
    let result = run(&tool, "Write-Output ok").await;
    assert_eq!((result.exit_code, &*visible(&result.stdout)), (0, "ok"));
    let result = run(&tool, "Write-Output $LASTEXITCODE").await;
    assert_eq!((result.exit_code, &*visible(&result.stdout)), (0, "3"));
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_powershell_reports_repeated_native_exit_code() {
    let tool = powershell(persistent());
    for _ in 0..3 {
        assert_eq!(run(&tool, "& /bin/sh -c 'exit 3'").await.exit_code, 3);
    }
    assert_eq!(run(&tool, "Write-Output ok").await.exit_code, 0);
    let result = run(&tool, "Write-Output $LASTEXITCODE").await;
    assert_eq!((result.exit_code, &*visible(&result.stdout)), (0, "3"));
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_powershell_utf8_roundtrip() {
    let result = run(&powershell(persistent()), "Write-Output 'café'").await;
    assert_eq!(visible(&result.stdout), "café");
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_powershell_returns_formatted_object_output() {
    let folder = tempdir().unwrap();
    let tool = powershell(persistent());
    let command = "[pscustomobject]@{ Marker = 'af-object' }; Write-Output 'af-trailing'";
    let result = run(&tool, command).await;
    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.contains("af-object") && result.stdout.contains("af-trailing"));
    let command = format!(
        "Get-Item -Force -LiteralPath '{}' | Select-Object Name",
        text(folder.path())
    );
    let result = run(&tool, &command).await;
    assert_eq!(result.exit_code, 0);
    let name = folder.path().file_name().unwrap().to_str().unwrap();
    assert!(result.stdout.contains(name), "{result:?}");
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_preserves_state_powershell() {
    let tool = powershell(persistent());
    run(&tool, "$env:AGENT_FRAMEWORK_TEST_MARKER = 'xyz'").await;
    let result = run(&tool, "Write-Output $env:AGENT_FRAMEWORK_TEST_MARKER").await;
    assert_eq!(visible(&result.stdout), "xyz");
    let result = run(&tool, "$x = 42; Write-Output $x").await;
    assert_eq!(visible(&result.stdout), "42");
    let result = run(&tool, "Write-Output $x").await;
    assert_eq!(visible(&result.stdout), "42");
    run(&tool, "function Get-Double { $x * 2 }").await;
    let result = run(&tool, "Get-Double").await;
    assert_eq!(visible(&result.stdout), "84");
}

#[tokio::test]
#[ignore = "needs PowerShell"]
async fn test_persistent_resets_workdir_each_call_by_default_powershell() {
    let folder = tempdir().unwrap();
    std::fs::create_dir(folder.path().join("sub")).unwrap();
    let tool = powershell(LocalShellOptions {
        workdir: Some(folder.path().to_owned()),
        ..persistent()
    });
    let records = crate::records::Records::start();
    run(&tool, "Set-Location -LiteralPath sub").await;
    let result = run(&tool, "(Get-Location).Path").await;
    assert_eq!(real(visible(&result.stdout)), real(folder.path()));
    assert_eq!(
        real(&records.of("shell.execution")[1]["workdir"]),
        real(folder.path())
    );
}
